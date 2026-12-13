use super::std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    vec,
    vec::Vec,
};
use super::*;
use core::marker::PhantomData;
use vna_core::{cal::Sample, console::wire::Serial};
use vna_hal::*;

#[derive(Clone, Copy)]
pub struct Sums;
impl sweep::Accumulator for Sums {
    fn reset(&mut self) {}
    fn process(&mut self, _: &AudioBlock) {}
    fn gamma(&self) -> Sample {
        [0.5, -0.25]
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum TouchEvent {
    Mode(vna_core::ui::TouchLine, PinMode),
    Drive(vna_core::ui::TouchLine, bool),
    Timer,
    Watchdog(bool),
}

pub struct FirstClear {
    pub color: u16,
    pub commands: Vec<u8>,
    pub backlight: Option<u16>,
    pub i2c_started: bool,
}

pub struct Signals {
    now: Cell<u32>,
    pub advance_on_clock_read: Cell<bool>,
    gate: sweep::Acquisition<Sums>,
    pub dma_budget: Cell<Option<u32>>,
    pub dma_callbacks: Cell<u32>,
    pub dma_wait_ticks: Cell<u32>,
    pub dma_waits: Cell<u32>,
    pub bus_down: Cell<bool>,
    pub codec_select_nack: Cell<bool>,
    bus_error: Cell<Option<I2cError>>,
    pub idles: Cell<u32>,
    pub synth_writes: Cell<usize>,
    pub i2c_xfers: Cell<usize>,
    pub rfdbg_mcu: Cell<RfdbgMcu>,
    pub rfdbg_sampled_at: Cell<Option<usize>>,
    pub codec_selections: RefCell<Vec<u8>>,
    pub scan_led_levels: RefCell<Vec<bool>>,
    pub battery: Cell<i16>,
    pub backlight: Cell<Option<u16>>,
    pub year: Cell<u16>,
    pub rtc_words: Cell<Option<(u32, u32)>>,
    pub rtc_busy: Cell<bool>,
    pub backup: Cell<[u32; app::BACKUP_WORDS]>,
    pub display_writes: Cell<usize>,
    screen_pixels: usize,
    pub full_screen_fills: Cell<usize>,
    pub first_screen_read: Cell<Option<(usize, usize)>>,
    pub first_clear: RefCell<Option<FirstClear>>,
    pub boot_pixels: RefCell<Vec<u8>>,
    i2c_started: Cell<bool>,
    pub fills: RefCell<Vec<(u16, usize)>>,
    pub output_at_clear: Cell<usize>,
    pub buttons: Cell<u8>,
    pub touch_events: RefCell<Vec<TouchEvent>>,
    pub touch_samples: RefCell<VecDeque<u16>>,
    pub card: RefCell<Option<super::image_spi::ImageSpiCard<Vec<u8>>>>,
    pub sd_bytes: Cell<usize>,
    pub lcd_commands: RefCell<Vec<u8>>,
    pub input: RefCell<VecDeque<u8>>,
    pub output: RefCell<Vec<u8>>,
    pub acquisition_at_prompt: Cell<(usize, u32)>,
    pub usb_output_limit: Cell<usize>,
    pub usb_enabled: Cell<bool>,
    pub usb_generation: Cell<u32>,
}

impl Signals {
    pub fn dma_callback(&self) {
        self.dma_callbacks.set(self.dma_callbacks.get() + 1);
        if self.gate.pending() == 0 {
            self.gate.note_idle_callback();
        } else {
            self.gate
                .block(&mut Sums, self.now.get(), &[[0; 2]; AUDIO_FRAMES]);
        }
    }

    fn audio_wait(&self, ticks: u32) {
        self.now.set(self.now.get().wrapping_add(ticks));
        self.dma_wait_ticks.set(self.dma_wait_ticks.get() + ticks);
        self.dma_waits.set(self.dma_waits.get() + 1);
        match self.dma_budget.get() {
            Some(0) => {}
            Some(left) => {
                self.dma_budget.set(Some(left - 1));
                self.dma_callback();
            }
            None => self.dma_callback(),
        }
    }
}
#[derive(Clone)]
pub struct Model(pub Rc<Signals>, Option<vna_core::ui::TouchLine>);
impl Model {
    fn new(screen_pixels: usize) -> Self {
        Self(
            Rc::new(Signals {
                now: Cell::new(0),
                advance_on_clock_read: Cell::new(true),
                gate: sweep::Acquisition::new(Sums),
                dma_budget: Cell::new(None),
                dma_callbacks: Cell::new(0),
                dma_wait_ticks: Cell::new(0),
                dma_waits: Cell::new(0),
                bus_down: Cell::new(false),
                codec_select_nack: Cell::new(false),
                bus_error: Cell::new(None),
                idles: Cell::new(0),
                synth_writes: Cell::new(0),
                i2c_xfers: Cell::new(0),
                rfdbg_mcu: Cell::new(RfdbgMcu::default()),
                rfdbg_sampled_at: Cell::new(None),
                codec_selections: RefCell::default(),
                scan_led_levels: RefCell::default(),
                battery: Cell::new(3700),
                backlight: Cell::new(None),
                year: Cell::new(2026),
                rtc_words: Cell::new(None),
                rtc_busy: Cell::new(false),
                backup: Cell::new([0; app::BACKUP_WORDS]),
                display_writes: Cell::new(0),
                screen_pixels,
                full_screen_fills: Cell::new(0),
                first_screen_read: Cell::new(None),
                first_clear: RefCell::new(None),
                boot_pixels: RefCell::default(),
                i2c_started: Cell::new(false),
                fills: RefCell::default(),
                output_at_clear: Cell::new(0),
                buttons: Cell::new(0),
                touch_events: RefCell::default(),
                touch_samples: RefCell::default(),
                card: RefCell::new(None),
                sd_bytes: Cell::new(0),
                lcd_commands: RefCell::default(),
                input: RefCell::default(),
                output: RefCell::default(),
                acquisition_at_prompt: Cell::new((0, 0)),
                usb_output_limit: Cell::new(usize::MAX),
                usb_enabled: Cell::new(true),
                usb_generation: Cell::new(0),
            }),
            None,
        )
    }
}
impl Audio for Model {
    type Sums = Sums;
    fn gate(&self) -> &sweep::Acquisition<Sums> {
        &self.0.gate
    }
    fn reference(&mut self, _: i32) {}
    fn capture(
        &mut self,
        _: u32,
        _: u32,
        _: u16,
        _: Option<bool>,
        samples: &mut [[u8; 2]; 192],
        _: &mut impl SystemControl,
    ) -> bool {
        if self.0.dma_budget.get() == Some(0) {
            return false;
        }
        samples.fill(17_i16.to_le_bytes());
        true
    }
}
impl I2c for Model {
    fn rfdbg_mcu(&self) -> RfdbgMcu {
        self.0.rfdbg_sampled_at.set(Some(self.0.i2c_xfers.get()));
        self.0.rfdbg_mcu.get()
    }
    fn write(&mut self, address: Address7, bytes: &[u8]) {
        self.0.i2c_xfers.set(self.0.i2c_xfers.get() + 1);
        if address.get() == 0x60 {
            self.0.synth_writes.set(self.0.synth_writes.get() + 1);
        }
        let codec_select = address.get() == 0x18 && bytes.first() == Some(&0x37) && bytes.len() == 5;
        if codec_select {
            self.0.codec_selections.borrow_mut().push(bytes[1]);
        }
        self.0.i2c_started.set(true);
        if self.0.bus_down.get() || (codec_select && self.0.codec_select_nack.get()) {
            self.0.bus_error.set(Some(I2cError::Nack));
        }
    }
    fn write_read(&mut self, address: Address7, bytes: &[u8], read: &mut [u8]) {
        I2c::write(self, address, bytes);
        read.fill(0);
    }
    fn take_error(&mut self) -> Option<I2cError> {
        self.0.bus_error.take()
    }
}
pub struct Selected<'a> {
    model: &'a Model,
    mode: SpiMode,
    data: bool,
}
impl SpiTransaction for Selected<'_> {
    fn faulted(&self) -> bool {
        false
    }
    fn set_display_data(&mut self, data: bool) {
        self.data = data;
    }
    fn write(&mut self, bytes: &[u8]) {
        let io = &self.model.0;
        if matches!(
            self.mode,
            SpiMode::SdInit | SpiMode::SdRead | SpiMode::SdWrite
        ) {
            if let Some(card) = io.card.borrow_mut().as_mut() {
                io.sd_bytes.set(io.sd_bytes.get() + bytes.len());
                for &byte in bytes {
                    card.xfer(byte);
                }
            }
        } else if matches!(self.mode, SpiMode::DisplayRead(_))
            && !self.data
            && bytes == [vna_drivers::lcd::commands::RAMRD]
            && io.first_screen_read.get().is_none()
        {
            io.first_screen_read
                .set(Some((io.full_screen_fills.get(), io.display_writes.get())));
        } else if self.mode == SpiMode::DisplayWrite {
            if !self.data {
                io.lcd_commands.borrow_mut().extend_from_slice(bytes);
            } else if !io.i2c_started.get() && io.lcd_commands.borrow().last() == Some(&0x2c) {
                io.boot_pixels.borrow_mut().extend_from_slice(bytes);
            }
        }
    }
    fn read(&mut self, dst: &mut [u8]) {
        dst.fill(0xff);
        if matches!(
            self.mode,
            SpiMode::SdInit | SpiMode::SdRead | SpiMode::SdWrite
        ) {
            if let Some(card) = self.model.0.card.borrow_mut().as_mut() {
                for byte in dst {
                    *byte = card.xfer(0xff);
                }
            }
        }
    }
    fn fill(&mut self, color: u16, count: usize) {
        let io = &self.model.0;
        io.fills.borrow_mut().push((color, count));
        if count == io.screen_pixels {
            if io.first_clear.borrow().is_none() {
                *io.first_clear.borrow_mut() = Some(FirstClear {
                    color,
                    commands: io.lcd_commands.borrow().clone(),
                    backlight: io.backlight.get(),
                    i2c_started: io.i2c_started.get(),
                });
            }
            io.full_screen_fills.set(io.full_screen_fills.get() + 1);
            io.output_at_clear.set(io.output.borrow().len());
        }
        self.model
            .0
            .display_writes
            .set(self.model.0.display_writes.get() + count);
    }
    fn transfer_in_place(&mut self, dst: &mut [u8]) {
        self.read(dst);
    }
    fn start_write(&mut self, src: &[u8], render: &mut dyn FnMut()) {
        self.model
            .0
            .display_writes
            .set(self.model.0.display_writes.get() + src.len() / 2);
        render();
    }
}
impl SpiBus for Model {
    type Selected<'a> = Selected<'a>;
    fn select(&mut self, mode: SpiMode) -> Selected<'_> {
        Selected {
            model: self,
            mode,
            data: false,
        }
    }
    fn idle_clocks(&mut self, _: usize, _: u32) {}
    fn take_fault(&mut self) -> bool {
        false
    }
}
impl Monotonic for Model {
    fn now(&self) -> Ticks {
        let now = self.0.now.get();
        if self.0.advance_on_clock_read.get() {
            self.0.now.set(now.wrapping_add(1));
        }
        Ticks(now)
    }
    fn delay(&self, duration: Ticks) {
        self.0.now.set(self.0.now.get() + duration.0);
    }
}
impl GpioPin for Model {
    fn configure(&mut self, mode: PinMode) {
        if let Some(line) = self.1 {
            self.0
                .touch_events
                .borrow_mut()
                .push(TouchEvent::Mode(line, mode));
        }
    }
    fn set_high(&mut self, high: bool) {
        if let Some(line) = self.1 {
            self.0
                .touch_events
                .borrow_mut()
                .push(TouchEvent::Drive(line, high));
        }
    }
    fn is_high(&self) -> bool {
        false
    }
}
impl Adc for Model {
    type Channel = u8;
    fn sample(&mut self, _: u8) -> u16 {
        self.0.touch_samples.borrow_mut().pop_front().unwrap_or(0)
    }
    fn vbat(&mut self) -> Option<i16> {
        Some(self.0.battery.get())
    }
}
impl Dac for Model {
    type Channel = u8;
    fn write(&mut self, channel: u8, code: u16) {
        assert_eq!(channel, 2);
        self.0.backlight.set(Some(code));
    }
}
impl AdcWatchdog for Model {
    fn set_touch_watchdog(&mut self, on: bool) {
        self.0
            .touch_events
            .borrow_mut()
            .push(TouchEvent::Watchdog(on));
    }
}
impl InputEdges for Model {
    type Input = u8;
    fn pending(&self) -> bool {
        false
    }
    fn poll(&mut self) -> Option<EdgeEvent<u8>> {
        None
    }
}
impl Rtc for Model {
    type Error = ();
    fn read(&self) -> Result<Calendar, ()> {
        Ok(Calendar {
            year: self.0.year.get(),
            month: 3,
            day: 4,
            hour: 5,
            minute: 6,
            second: 7,
        })
    }
    fn set(&mut self, time: Calendar) -> Result<(), ()> {
        self.0.rtc_words.set(None);
        self.0.year.set(time.year);
        Ok(())
    }
}
impl RtcControl for Model {
    fn read_bcd(&self) -> vna_hal::RtcRegisters {
        if let Some((date, time)) = self.0.rtc_words.get() {
            return vna_hal::RtcRegisters::masked(date, time);
        }
        self.read()
            .ok()
            .and_then(vna_hal::RtcRegisters::from_calendar)
            .unwrap_or_default()
    }
    fn write_bcd(&mut self, date: u32, time: u32) -> bool {
        if self.0.rtc_busy.get() {
            return false;
        }
        self.0.rtc_words.set(Some((date, time)));
        true
    }
    fn trim_ppm(&self) -> f32 {
        0.
    }
    fn set_trim_ppm(&mut self, _: f32) -> Result<(), ()> {
        Ok(())
    }
    fn output_512hz(&self) -> bool {
        false
    }
    fn set_output_512hz(&mut self, _: bool) {}
    fn backup_word(&self, index: u8) -> Result<u32, ()> {
        self.0.backup.get().get(index as usize).copied().ok_or(())
    }
    fn set_backup_word(&mut self, index: u8, value: u32) -> Result<(), ()> {
        let mut words = self.0.backup.get();
        *words.get_mut(index as usize).ok_or(())? = value;
        self.0.backup.set(words);
        Ok(())
    }
}
impl SystemControl for Model {
    fn unique_id(&self) -> [u32; 3] {
        [0; 3]
    }
    fn reset(&mut self) -> ! {
        panic!("unexpected reset")
    }
    fn enter_dfu(&mut self) -> ! {
        panic!("unexpected DFU")
    }
    fn idle(&mut self) {
        self.0.idles.set(self.0.idles.get() + 1);
        self.delay(Ticks::from_ms(1));
    }
    fn wait_for_interrupt(&mut self) {
        self.0.audio_wait(if self.0.dma_budget.get() == Some(0) {
            100
        } else {
            25
        });
    }
    fn sleep_dma_ticks(&mut self, ticks: Ticks) {
        self.0.audio_wait(ticks.0);
    }
}
impl Cdc for Model {
    fn reset(&mut self, enabled: bool) {
        self.0.usb_enabled.set(enabled);
    }
    fn connected(&self) -> bool {
        self.0.usb_enabled.get()
    }
    fn generation(&self) -> u32 {
        self.0.usb_generation.get()
    }
    fn read(&mut self, dst: &mut [u8]) -> usize {
        let mut queue = self.0.input.borrow_mut();
        let count = dst.len().min(queue.len());
        for byte in &mut dst[..count] {
            *byte = queue.pop_front().unwrap();
        }
        count
    }
    fn write(&mut self, src: &[u8], _: Ticks) -> usize {
        let mut output = self.0.output.borrow_mut();
        let count = src.len().min(self.0.usb_output_limit.get().saturating_sub(output.len()));
        output.extend_from_slice(&src[..count]);
        if count != 0 && output.ends_with(b"ch> ") {
            self.0.acquisition_at_prompt.set((
                self.0.codec_selections.borrow().len(),
                self.0.dma_callbacks.get(),
            ));
        }
        count
    }
}
impl Serial for Model {
    fn reset(&mut self) {}
    fn set_console_baud(&mut self, _: u32) -> bool {
        true
    }
    fn read(&mut self, _: &mut [u8], _: Ticks) -> usize {
        0
    }
    fn write(&mut self, src: &[u8], _: Ticks) -> usize {
        src.len()
    }
}
pub struct Memory {
    start: u32,
    bytes: Vec<u8>,
}
impl Flash for Memory {
    type Error = ();
    fn view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        let start = address.checked_sub(self.start).ok_or(())? as usize;
        self.bytes.get(start..start + len).ok_or(())
    }
    fn erase_page(&mut self, address: u32) -> Result<(), ()> {
        let i = (address - self.start) as usize;
        self.bytes
            .get_mut(i..i + storage::PAGE_SIZE as usize)
            .ok_or(())?
            .fill(0xff);
        Ok(())
    }
    fn program(&mut self, address: u32, words: &[u16]) -> Result<(), ()> {
        let i = (address - self.start) as usize;
        let dest = self.bytes.get_mut(i..i + 2 * words.len()).ok_or(())?;
        for (pair, src) in dest.chunks_exact_mut(2).zip(words) {
            pair.copy_from_slice(&src.to_le_bytes());
        }
        Ok(())
    }
}
impl hal::ProgramFlash for Memory {
    fn program_view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        self.view(address, len)
    }
}
pub struct TestHal<B>(PhantomData<B>);
impl<B: Profile<N>, const N: usize> Hal<N> for TestHal<B> {
    type Board = B;
    type Pin = Model;
    type Spi = Model;
    type I2c = Model;
    type Flash = Memory;
    type Dac = Model;
    const BACKLIGHT_CHANNEL: u8 = 2;
    type Adc = Model;
    type Rtc = Model;
    type Inputs = Model;
    type System = Model;
    type Clock = Model;
    type Audio = Model;
    fn input_request(i: u8) -> u8 {
        i
    }
    fn buttons(inputs: &Model) -> u8 {
        inputs.0.buttons.get()
    }
    fn drive_scan_led(system: &mut Model, high: bool) {
        system.0.scan_led_levels.borrow_mut().push(high);
    }
    fn start_touch_timer(adc: &mut Model) {
        adc.0.touch_events.borrow_mut().push(TouchEvent::Timer);
    }
    fn touch_channel(_: vna_core::ui::TouchAxis) -> u8 {
        0
    }
}
pub fn with_board<B: Profile<N>, const N: usize>(
    prepare: impl FnOnce(&mut AppState<N>, &mut Memory),
    run: impl FnOnce(&mut AppState<N>, &mut Port<'_, TestHal<B>, N>, &Signals),
) {
    with_backup_board::<B, N>([0; app::BACKUP_WORDS], prepare, run);
}
pub fn with_backup_board<B: Profile<N>, const N: usize>(
    words: [u32; app::BACKUP_WORDS],
    prepare: impl FnOnce(&mut AppState<N>, &mut Memory),
    run: impl FnOnce(&mut AppState<N>, &mut Port<'_, TestHal<B>, N>, &Signals),
) {
    let m = Model::new((B::LCD_WIDTH * B::LCD_HEIGHT) as usize);
    m.0.backup.set(words);
    let mut flash = Memory {
        start: storage::FLASH_BASE,
        bytes: vec![0xff; (B::CAPS.storage.flash_end - storage::FLASH_BASE) as usize],
    };
    let mut app = AppState::zeroed();
    load_config::<B, N>(&mut app, &flash);
    prepare(&mut app, &mut flash);
    let mut graph = Graph::zeroed();
    let mut measurements = Measurements::new();
    let mut workspace = hal::workspace::HWorkspace::new();
    let mut usb = m.clone();
    let mut uart = m.clone();
    let mut console = None;
    let mut port = boot(
        &mut app,
        Hardware::<TestHal<B>, N> {
            measurements: &mut measurements,
            graph: &mut graph,
            workspace: &mut workspace,
            lcd_reset: m.clone(),
            touch: {
                use vna_core::ui::TouchLine::*;
                [XP, XN, YP, YN].map(|line| Model(m.0.clone(), Some(line)))
            },
            spi: m.clone(),
            i2c: m.clone(),
            flash,
            rtc: m.clone(),
            adc: m.clone(),
            dac: m.clone(),
            system: m.clone(),
            inputs: m.clone(),
            clock: &m,
            audio: m.clone(),
            cdc: &mut usb,
            uart: &mut uart,
            console: &mut console,
        },
    );
    port.draw(&mut app);
    run(&mut app, &mut port, &m.0);
}
pub fn shell<B: Profile<N>, const N: usize>(
    app: &mut AppState<N>,
    port: &mut Port<'_, TestHal<B>, N>,
    io: &Signals,
    line: &[u8],
) -> Vec<u8> {
    port.service_nested(app);
    io.output.borrow_mut().clear();
    io.input.borrow_mut().extend(line);
    io.input.borrow_mut().push_back(b'\r');
    port.service_nested(app);
    port.service_top(app);
    core::mem::take(&mut *io.output.borrow_mut())
}
