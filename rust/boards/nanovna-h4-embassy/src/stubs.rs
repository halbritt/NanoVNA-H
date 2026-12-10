//! P3 stub board implementations (W1 lane).
//!
//! Every `vna-hal` trait gets a production-shaped implementation so the
//! P3 release link keeps the real `vna-app` call paths live (plan M0 P3).
//! Bodies are return-default stubs, except where a raw register read is
//! the whole job today: the TIM2 counter, the factory unique ID and the
//! flash views.  Each stub names the lane that replaces it with the real
//! driver; the README P3 arithmetic table carries the byte allowance for
//! that replacement.  Nothing here has run on hardware.
use vna_core::{
    dsp::{Accumulate as _, F303Accumulator, SinCosTable},
    sweep::{self, Acquisition},
};
use vna_hal as hal;

fn reg(address: usize) -> u32 {
    // MMIO read; the addresses below are fixed STM32F303 peripheral
    // registers, always mapped and word-aligned.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

/// Board clock over the free-running TIM2 counter (L4 owns its setup;
/// plan section 3.2 keeps TIM2 native at 100 kHz for `BoardClock`).
pub struct BoardClock;
// TIM2 CNT register, STM32F303 TIM2 base 0x4000_0000 + 0x24.
const TIM2_CNT: usize = 0x4000_0024;
impl hal::Monotonic for BoardClock {
    fn now(&self) -> hal::Ticks {
        hal::Ticks(reg(TIM2_CNT))
    }
    fn delay(&self, duration: hal::Ticks) {
        let start = self.now();
        while self.now().elapsed_since(start).0 < duration.0 {
            cortex_m::asm::wfi();
        }
    }
}

/// GPIO pin stub (L7 replaces with the PAC GPIO driver).
pub struct Pin(pub u8);
impl hal::GpioPin for Pin {
    fn configure(&mut self, _mode: hal::PinMode) {}
    fn set_high(&mut self, _high: bool) {}
    fn is_high(&self) -> bool {
        false
    }
}

/// I2C1 stub (L6 replaces with the custom `I2c1Port` over `pac::I2C1`).
pub struct I2cPort;
impl hal::I2c for I2cPort {
    fn write(&mut self, _address: hal::Address7, _bytes: &[u8]) {}
    fn write_read(&mut self, _address: hal::Address7, _write: &[u8], _read: &mut [u8]) {}
    fn take_error(&mut self) -> Option<hal::I2cError> {
        None
    }
}

/// SPI1 stub (L7 replaces with the polled PAC `Spi1Dma`).  Reads fill
/// 0xff, matching the faulted-bus contract, so panel/SD call paths keep
/// their production shapes.
pub struct Spi;
pub struct SpiTx;
impl hal::SpiTransaction for SpiTx {
    fn faulted(&self) -> bool {
        true
    }
    fn set_display_data(&mut self, _data: bool) {}
    fn write(&mut self, _data: &[u8]) {}
    fn read(&mut self, dst: &mut [u8]) {
        dst.fill(0xff);
    }
    fn fill(&mut self, _word: u16, _count: usize) {}
    fn transfer_in_place(&mut self, data: &mut [u8]) {
        data.fill(0xff);
    }
    fn start_write(&mut self, _data: &[u8], render: &mut dyn FnMut()) {
        render();
    }
}
impl hal::SpiBus for Spi {
    type Selected<'a> = SpiTx;
    fn select(&mut self, _mode: hal::SpiMode) -> SpiTx {
        SpiTx
    }
    fn idle_clocks(&mut self, _bytes: usize, _max_hz: u32) {}
    fn take_fault(&mut self) -> bool {
        true
    }
}

/// Flash stub (L4 replaces erase/program with the PAC halfword port).
/// The views are real: saved data is memory-mapped flash.
pub struct FlashPort;
const SAVED: core::ops::Range<u32> = 0x0802_3800..0x0804_0000;
const WHOLE: core::ops::Range<u32> = 0x0800_0000..0x0804_0000;
fn view<'a>(range: &core::ops::Range<u32>, address: u32, len: usize) -> Result<&'a [u8], ()> {
    let end = address.checked_add(len as u32).ok_or(())?;
    if address < range.start || end > range.end {
        return Err(());
    }
    // The range is checked against the memory-mapped flash window, so
    // the slice is in-bounds and never mutated through this view.
    Ok(unsafe { core::slice::from_raw_parts(address as *const u8, len) })
}
impl hal::Flash for FlashPort {
    type Error = ();
    fn view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        view(&SAVED, address, len)
    }
    fn erase_page(&mut self, _page_address: u32) -> Result<(), ()> {
        Err(())
    }
    fn program(&mut self, _address: u32, _halfwords: &[u16]) -> Result<(), ()> {
        Err(())
    }
}
impl hal::ProgramFlash for FlashPort {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        view(&WHOLE, address, len)
    }
}

/// RTC stub (L4 replaces with the PAC RTC port).
pub struct RtcPort;
impl hal::Rtc for RtcPort {
    type Error = ();
    fn read(&self) -> Result<hal::Calendar, ()> {
        Err(())
    }
    fn set(&mut self, _time: hal::Calendar) -> Result<(), ()> {
        Err(())
    }
}
impl hal::RtcControl for RtcPort {
    fn trim_ppm(&self) -> f32 {
        0.0
    }
    fn set_trim_ppm(&mut self, _ppm: f32) -> Result<(), ()> {
        Err(())
    }
    fn output_512hz(&self) -> bool {
        false
    }
    fn set_output_512hz(&mut self, _enabled: bool) {}
    fn backup_word(&self, _index: u8) -> Result<u32, ()> {
        Ok(0)
    }
    fn set_backup_word(&mut self, _index: u8, _word: u32) -> Result<(), ()> {
        Err(())
    }
}

/// ADC stub (L7 replaces with the PAC ADC1/ADC2 port).
#[derive(Clone, Copy)]
pub enum AdcChannel {
    TouchX,
    TouchY,
}
pub struct Analog;
impl hal::Adc for Analog {
    type Channel = AdcChannel;
    fn vbat(&mut self) -> Option<i16> {
        None
    }
    fn sample(&mut self, _channel: AdcChannel) -> u16 {
        0
    }
}
impl hal::AdcWatchdog for Analog {
    fn set_touch_watchdog(&mut self, _enabled: bool) {}
}

/// DAC stub (L7 replaces with `embassy_stm32::dac::DacChannel`).
#[derive(Clone, Copy)]
pub enum DacChannel {
    Two,
}
pub struct DacPort;
impl hal::Dac for DacPort {
    type Channel = DacChannel;
    fn write(&mut self, _channel: DacChannel, _code: u16) {}
}

/// Input-edge stub (L7 replaces with the PAC EXTI timestamp ring).
#[derive(Clone, Copy)]
pub enum Input {
    Touch,
    Lever,
}
pub struct Inputs;
impl hal::InputEdges for Inputs {
    type Input = Input;
    fn pending(&self) -> bool {
        false
    }
    fn poll(&mut self) -> Option<hal::EdgeEvent<Input>> {
        None
    }
}

/// System stub (L4 replaces enter_dfu with the quiesce-and-jump port).
pub struct System;
// STM32F303 factory unique ID, 96 bits at 0x1FFF_F7AC.
const UID: usize = 0x1FFF_F7AC;
impl hal::SystemControl for System {
    fn unique_id(&self) -> [u32; 3] {
        [reg(UID), reg(UID + 4), reg(UID + 8)]
    }
    fn reset(&mut self) -> ! {
        cortex_m::peripheral::SCB::sys_reset()
    }
    fn enter_dfu(&mut self) -> ! {
        loop {
            cortex_m::asm::wfi();
        }
    }
    fn idle(&mut self) {
        cortex_m::asm::wfi();
    }
    fn wait_for_interrupt(&mut self) {
        cortex_m::asm::wfi();
    }
}

/// CDC stub (L5 replaces with the TIM7 Embassy USB pump rings).
pub struct Usb;
impl hal::Cdc for Usb {
    fn reset(&mut self, _enabled: bool) {}
    fn connected(&self) -> bool {
        false
    }
    fn generation(&self) -> u32 {
        0
    }
    fn read(&mut self, _dst: &mut [u8]) -> usize {
        0
    }
    fn write(&mut self, _src: &[u8], _timeout: hal::Ticks) -> usize {
        0
    }
}

/// USART1 stub (L5 replaces with the BufferedUart pump).
pub struct Serial;
impl hal::Uart for Serial {
    type Error = ();
    fn reset(&mut self) {}
    fn set_baud(&mut self, _baud: u32) -> Result<(), ()> {
        Err(())
    }
    fn read(&mut self, _dst: &mut [u8], _timeout: hal::Ticks) -> usize {
        0
    }
    fn write(&mut self, _src: &[u8], _timeout: hal::Ticks) -> usize {
        0
    }
}

/// Audio stub (L6 replaces start/capture with the I2S2 DMA port).  The
/// DSP accumulator and its gate are the real production types, as in
/// the retained board (`rust/boards/nanovna-h/audio.rs:5,14,30`), so
/// the sweep DSP call shape links at full size.
#[derive(Clone, Copy)]
pub struct Sums(F303Accumulator);
impl sweep::Accumulator for Sums {
    fn reset(&mut self) {
        self.0.reset();
    }
    fn process(&mut self, block: &hal::AudioBlock) {
        // Only the audio owner calls this; REFERENCE is written whole
        // under a critical section in `reference` below.
        self.0.process(unsafe { &*(&raw const REFERENCE) }, block);
    }
    fn gamma(&self) -> [f32; 2] {
        self.0.gamma()
    }
}
const EMPTY: Sums = Sums(F303Accumulator::new());
static GATE: Acquisition<Sums> = Acquisition::new(EMPTY);
static mut REFERENCE: SinCosTable = SinCosTable::ZERO;

pub struct BoardAudio;
impl vna_app::Audio for BoardAudio {
    type Sums = Sums;
    fn gate(&self) -> &Acquisition<Sums> {
        &GATE
    }
    fn reference(&mut self, offset: i32) {
        let mut table = SinCosTable::ZERO;
        table.generate(offset);
        critical_section::with(|_| unsafe { (&raw mut REFERENCE).write(table) });
    }
    fn capture(
        &mut self,
        _now: u32,
        _delay: u32,
        _bandwidth: u16,
        _lane: Option<bool>,
        _samples: &mut [[u8; 2]; 192],
        _system: &mut impl hal::SystemControl,
    ) -> bool {
        false
    }
}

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
        match input {
            Input::Touch => vna_core::app::op::TOUCH,
            Input::Lever => vna_core::app::op::LEVER,
        }
    }
    fn buttons(_inputs: &Inputs) -> u8 {
        0
    }
    fn touch_channel(axis: vna_core::ui::TouchAxis) -> AdcChannel {
        match axis {
            vna_core::ui::TouchAxis::X => AdcChannel::TouchX,
            vna_core::ui::TouchAxis::Y => AdcChannel::TouchY,
        }
    }
    type Clock = BoardClock;
    type Audio = BoardAudio;
}

