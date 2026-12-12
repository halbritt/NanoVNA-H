//! USB-controlled F072 instrument. The normal panel firmware has a separate entry point.
#[path = "calibration_ui.rs"]
mod calibration_ui;
#[path = "panel.rs"]
mod panel;
use super::{State, T13_APP, audio};
use crate::{
    Board, BoardClock,
    peripherals::{FlashPort, I2cPort, Input, Inputs, System, Usb},
};
use core::sync::atomic::Ordering;
use panel::{Mode, Panel};
use vna_app::Audio;
use vna_core::{
    app::{PlotHooks, SettingsHooks, capture, sweep_mask},
    cal::Grid,
    headless::{self as wire, Decoder, Error, Operation, Request},
    storage::{self, H_POINTS, Storage, Trace},
    sweep::{self, Acquisition, Instrument},
};
use vna_drivers::{
    si5351::{BandMode, DriveStrength, Si5351, Target, sweep_start_delay},
    tlv320aic3204::{Channel, Tlv320Aic3204},
};
use vna_hal::{Cdc, Edge, EdgeEvent, InputEdges, Monotonic, SystemControl, Ticks};

const _: () = assert!(vna_app::VERSION.len() + 2 <= wire::MAX_PAYLOAD);
const WRITE_TIMEOUT: Ticks = Ticks::from_ms(100);
const RECORD_BYTES: usize = 20;
const RECORDS_PER_FRAME: usize = 8;

// The instrument thread alone owns the buffers. Send and receive storage are
// independent because the sweep services USB while waiting for each audio block.
struct Buffers {
    decoder: Decoder,
    packet: [u8; 64],
    payload: [u8; wire::MAX_PAYLOAD],
    encoded: [u8; wire::MAX_WIRE],
}

static mut BUFFERS: Buffers = Buffers {
    decoder: Decoder::new(),
    packet: [0; 64],
    payload: [0; wire::MAX_PAYLOAD],
    encoded: [0; wire::MAX_WIRE],
};

struct Link {
    usb: Usb,
    buf: &'static mut Buffers,
    generation: u32,
    cursor: usize,
    end: usize,
    needs_delimiter: bool,
    sent_in_session: bool,
}

impl Link {
    fn connected(&self) -> bool {
        self.usb.connected() && self.usb.generation() == self.generation
    }

    fn sync(&mut self) {
        let generation = self.usb.generation();
        if generation != self.generation || !self.usb.connected() {
            self.generation = generation;
            self.cursor = 0;
            self.end = 0;
            self.buf.decoder.reset();
            // A USB reset can discard the suffix of a frame after the CDC
            // queue accepted it. Terminate that prefix on the next reply.
            self.needs_delimiter |= self.sent_in_session;
            self.sent_in_session = false;
        }
    }

    // At most one new endpoint packet per service point, even under an RX flood.
    fn next(&mut self) -> Option<Request> {
        if !self.connected() {
            return None;
        }
        if self.cursor == self.end {
            self.cursor = 0;
            self.end = self.usb.read(&mut self.buf.packet);
            if !self.connected() {
                return None;
            }
        }
        while self.cursor < self.end {
            let b = self.buf.packet[self.cursor];
            self.cursor += 1;
            if let Some(req) = self.buf.decoder.push(b) {
                return Some(req);
            }
        }
        None
    }

    fn send(&mut self, kind: u8, id: u16, len: usize) -> bool {
        if !self.connected() {
            return false;
        }
        if self.needs_delimiter {
            if self.usb.write(&[0], WRITE_TIMEOUT) != 1 || !self.connected() {
                return false;
            }
            self.needs_delimiter = false;
        }
        let n = wire::encode(kind, id, &self.buf.payload[..len], &mut self.buf.encoded)
            .expect("bounded v1 reply");
        let written = self.usb.write(&self.buf.encoded[..n], WRITE_TIMEOUT);
        self.sent_in_session |= written != 0;
        self.needs_delimiter = written != 0 && written != n;
        written == n && self.connected()
    }

    fn error(&mut self, id: u16, error: Error) {
        self.buf.payload[0] = error as u8;
        self.send(wire::ERROR, id, 1);
    }

    fn busy(&mut self) {
        if let Some(other) = self.next() {
            self.error(other.id, Error::Busy);
        }
    }

    fn hello(&mut self, id: u16) {
        let version = vna_app::VERSION.as_bytes();
        self.buf.payload[..2].copy_from_slice(&(H_POINTS as u16).to_le_bytes());
        self.buf.payload[2..2 + version.len()].copy_from_slice(version);
        self.send(wire::HELLO_REPLY, id, 2 + version.len());
    }

    fn measurements(&mut self, id: u16, state: &State, count: u16) {
        for first in (0..usize::from(count)).step_by(RECORDS_PER_FRAME) {
            self.busy();
            let n = (usize::from(count) - first).min(RECORDS_PER_FRAME);
            self.buf.payload[..2].copy_from_slice(&(first as u16).to_le_bytes());
            for (i, row) in self.buf.payload[2..2 + n * RECORD_BYTES]
                .chunks_exact_mut(RECORD_BYTES)
                .enumerate()
            {
                let index = first + i;
                row[..4].copy_from_slice(&state.frequency(index as u16).to_le_bytes());
                let [s11, s21] = [state.measured[0][index], state.measured[1][index]];
                for (out, value) in row[4..].chunks_exact_mut(4).zip(s11.into_iter().chain(s21)) {
                    out.copy_from_slice(&value.to_le_bytes());
                }
            }
            if !self.send(wire::DATA, id, 2 + n * RECORD_BYTES) {
                return;
            }
        }
        self.buf.payload[..2].copy_from_slice(&count.to_le_bytes());
        self.send(wire::DONE, id, 2);
    }
}

// A click belongs to the page on which it was made. Require a stable
// press and a stable return to neutral. Rolling into another contact or
// overflowing the interrupt queue suppresses the gesture until release.
#[derive(Default)]
struct Rocker {
    contacts: u8,
    changed: Ticks,
    gesture: u8,
    pressed: bool,
    ambiguous: bool,
}

impl Rocker {
    fn new(inputs: &mut Inputs) -> Self {
        unsafe extern "C" {
            fn vna_rocker_enable_release();
        }
        critical_section::with(|_| {
            unsafe { vna_rocker_enable_release() };
            while inputs.poll().is_some() {}
            let contacts = unsafe { crate::vna_rocker_contacts() };
            Self {
                contacts,
                changed: BoardClock.now(),
                ambiguous: contacts != 0,
                ..Self::default()
            }
        })
    }

    fn click(&mut self, inputs: &mut Inputs) -> Option<Input> {
        while let Some(event) = inputs.poll() {
            let (input, edge, at) = match event {
                EdgeEvent::Edge { input, edge, at } => (input, edge, at),
                EdgeEvent::Overflow => {
                    // Without a complete history, rearm only after a fresh neutral interval.
                    while inputs.poll().is_some() {}
                    self.contacts = unsafe { crate::vna_rocker_contacts() };
                    self.gesture = self.contacts;
                    self.pressed = false;
                    self.ambiguous = true;
                    self.changed = BoardClock.now();
                    continue;
                }
            };
            let bit = match input {
                Input::Lever1 => 2,
                Input::Push => 4,
                Input::Lever2 => 8,
                Input::Touch => continue,
            };
            // Finish the preceding interval at the interrupt time. A press and
            // its release can both be queued before an LCD redraw finishes.
            let click = self.settled(at);
            match edge {
                Edge::Rising => self.contacts |= bit,
                Edge::Falling => self.contacts &= !bit,
            }
            self.gesture |= self.contacts;
            self.changed = at;
            if click.is_some() {
                return click;
            }
        }
        self.settled(BoardClock.now())
    }

    fn settled(&mut self, now: Ticks) -> Option<Input> {
        if now.elapsed_since(self.changed).0 < Ticks::from_ms(20).0 {
            return None;
        }
        if self.contacts != 0 {
            self.pressed = true;
            return None;
        }
        let gesture = core::mem::take(&mut self.gesture);
        let pressed = core::mem::take(&mut self.pressed);
        if core::mem::take(&mut self.ambiguous) || !pressed {
            return None;
        }
        match gesture {
            2 => Some(Input::Lever1),
            4 => Some(Input::Push),
            8 => Some(Input::Lever2),
            _ => None,
        }
    }
}

struct Radio {
    panel: Panel,
    inputs: Inputs,
    local_running: bool,
    link: Link,
    synth: Si5351,
    i2c: I2cPort,
    system: System,
    fault: bool,
    flash: FlashPort,
    storage: Storage<H_POINTS>,
    wizard: calibration_ui::Wizard,
    switch: Rocker,
    local_click: Option<Input>,
    last_scan_mask: u16,
    last_scan_id: u16,
}

impl Radio {
    fn initialize(&mut self) {
        self.synth.reset_cache();
        let mode = self.synth.band_mode();
        self.fault = self.synth.init(&mut self.i2c, &BoardClock, mode).is_err()
            || Tlv320Aic3204::init(&mut self.i2c).is_err()
            // The codec reset leaves the measurement ADC input disconnected.
            // Establish the first route before the existing settling interval.
            || Tlv320Aic3204::select(&mut self.i2c, Channel::Reflection).is_err();
        BoardClock.delay(Ticks::from_ms(200));
        self.i2c.use_working_timing();
    }

    fn calibration_status(&mut self, id: u16, state: &State) {
        let grid = state.props.calibration_grid();
        let out = &mut self.link.buf.payload;
        out[0..2].copy_from_slice(
            &self
                .storage
                .last_slot()
                .unwrap_or(storage::NO_SAVE_SLOT)
                .to_le_bytes(),
        );
        out[2..4].copy_from_slice(&state.props.calibration_status.to_le_bytes());
        out[4..8].copy_from_slice(&grid.start.to_le_bytes());
        out[8..12].copy_from_slice(&grid.stop.to_le_bytes());
        out[12..14].copy_from_slice(&grid.points.to_le_bytes());
        out[14..16].copy_from_slice(&self.last_scan_id.to_le_bytes());
        out[16..18].copy_from_slice(&self.last_scan_mask.to_le_bytes());
        self.link.send(wire::CAL_STATUS_REPLY, id, 18);
    }

    #[inline(never)]
    fn rocker(&mut self, state: &mut State) {
        let Some(input) = self
            .local_click
            .take()
            .or_else(|| self.switch.click(&mut self.inputs))
        else {
            return;
        };
        if self.wizard.active() {
            self.calibration_input(state, input);
        } else if input == Input::Push && self.panel.available() {
            self.open_calibration(state);
        } else {
            self.local_running = input == Input::Lever2;
            self.panel.mode(if self.local_running {
                Mode::Run
            } else {
                Mode::Hold
            });
        }
    }

    // Service USB and the rocker between local points, including with no host attached.
    fn local_point(&mut self, state: &mut State) {
        if self.fault {
            self.initialize();
        }
        let mask = state.reacquire_mask();
        if !self.fault && sweep::sweep(state, self, true, mask) {
            self.panel.measurement(state);
        } else if self.fault || state.sweep_point() == 0 {
            self.local_running = false;
            self.panel.mode(Mode::Fault);
        }
        self.system.idle();
    }

    fn scan(&mut self, state: &mut State, id: u16, grid: Grid) {
        self.local_running = false;
        self.panel.mode(Mode::Host);
        self.last_scan_mask = 0;
        self.last_scan_id = id;
        if self.fault {
            self.initialize();
        }
        let channels = sweep_mask::CH0_MEASURE | sweep_mask::CH1_MEASURE;
        let required = capture::CH0 | capture::CH1 | capture::FROZEN;
        if self.fault || state.acquisition_unavailable() {
            self.panel.mode(Mode::Fault);
            self.link.error(id, Error::Acquisition);
            return;
        }
        let mask = sweep::scan(state, self, grid, channels, 0);
        if mask != 0
            && state.capture_flags() & required == required
            && state.measured.iter().all(|channel| {
                channel[..usize::from(grid.points)]
                    .iter()
                    .flatten()
                    .all(|value| value.is_finite())
            })
        {
            self.last_scan_mask = mask;
            self.link.measurements(id, state, grid.points);
            self.panel.mode(Mode::Hold);
            self.panel.measurement(state);
        } else {
            self.panel.mode(Mode::Fault);
            self.link.error(id, Error::Acquisition);
        }
    }
}

impl Instrument<H_POINTS> for Radio {
    type Accumulator = audio::Sums;
    const SWEEP_START_DELAY: u32 = sweep_start_delay(Target::H).0;
    const CHANNEL_CHANGE_DELAY: u32 = 20;
    const PLOT_WIDTH: u16 = 0;
    // Both codecs deliver 48 stereo frames at 192 kHz. Use the bounded wait
    // so a stopped audio clock cannot hold the USB interface indefinitely.
    const BOUND_DMA: bool = true;

    fn acquisition(&self) -> &Acquisition<audio::Sums> {
        audio::BoardAudio.gate()
    }
    fn now(&self) -> u32 {
        BoardClock.now().0
    }
    fn operation_requested(&mut self) -> bool {
        false
    }
    fn rf_failed(&self) -> bool {
        self.fault
            || self.wizard.cancelled
            || (!self.local_running && !self.wizard.active() && !self.link.connected())
    }
    fn yield_after_point(&self) -> bool {
        self.local_running
    }
    fn set_frequency(&mut self, hz: u32, power: u8) -> u32 {
        match self.synth.set_frequency(
            &mut self.i2c,
            &BoardClock,
            hz,
            DriveStrength::from_raw(power),
        ) {
            Ok(delay) => delay.systime_ticks(Target::H),
            Err(_) => {
                self.fault = true;
                0
            }
        }
    }
    fn harmonic_level(&self, hz: u32) -> u32 {
        u32::from(self.synth.harmonic_level(hz))
    }
    fn select_channel(&mut self, channel: u8) {
        let channel = if channel == 0 {
            Channel::Reflection
        } else {
            Channel::Transmission
        };
        self.fault = Tlv320Aic3204::select(&mut self.i2c, channel).is_err();
    }
    fn scanning(&mut self, active: bool) {
        unsafe extern "C" {
            fn vna_drive_scan_led(high: bool);
        }
        unsafe { vna_drive_scan_led(!active) }
    }
    fn draw_progress(&mut self, _: &mut State, _: u16, _: u16) {}
    fn erase_progress(&mut self, _: &mut State, _: u16) {}
    fn poll_console(&mut self, _: &mut State) -> bool {
        if self.wizard.active() {
            self.poll_calibration_cancel();
        } else if self.local_running {
            // Slow local points can outlast a complete click. Keep sampling
            // the contacts, then service the click between points.
            if let Some(click) = self.switch.click(&mut self.inputs) {
                self.local_click.get_or_insert(click);
            }
        }
        if !self.local_running {
            self.link.busy();
        }
        false
    }
    fn idle(&mut self) {
        self.system.idle()
    }
    fn wait_for_interrupt(&mut self) {
        self.system.wait_for_interrupt()
    }
    fn sleep_dma_ticks(&mut self, ticks: u32) {
        self.system.sleep_dma_ticks(Ticks(ticks));
    }
}

struct NoDisplay;
impl PlotHooks for NoDisplay {
    fn update_grid(&mut self, _: u32, _: u32) {}
    fn request_to_draw_marker(&mut self, _: &[Trace; 4], _: u16) {}
    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        vna_core::plot::defaults(kind)
    }
}
impl SettingsHooks<H_POINTS> for NoDisplay {
    fn set_measure_mode(&mut self, state: &mut State, mode: u8) {
        state.props.measurement = mode;
    }
}

#[inline(never)]
fn boot(state: &mut State) -> Radio {
    let mut board = Board::take().unwrap();
    let mut storage = Storage::new(storage::H);
    let backup = vna_app::read_backup(&board.rtc);
    let startup = state.load_config(&storage, &board.flash, &backup);
    state.load_slot(&mut storage, &board.flash, startup, &mut NoDisplay);
    audio::BoardAudio.reference(state.config.if_frequency);
    audio::install(&mut board);
    unsafe { crate::vna_start_console() };
    let switch = Rocker::new(&mut board.inputs);
    let mut radio = Radio {
        panel: Panel::new(
            board.pins.lcd_reset,
            board.spi,
            storage.last_slot(),
            state.props.calibration_status & vna_core::cal::APPLY != 0,
        ),
        inputs: board.inputs,
        local_running: false,
        synth: Si5351::new(
            BandMode::from_raw(state.config.band_mode.into()),
            state.config.crystal_frequency,
            state.config.harmonic_threshold,
            state.config.if_frequency,
        ),
        i2c: board.i2c,
        system: board.system,
        fault: false,
        storage,
        flash: board.flash,
        wizard: calibration_ui::Wizard::new(),
        switch,
        local_click: None,
        last_scan_mask: 0,
        last_scan_id: 0,
        link: Link {
            generation: board.cdc.generation(),
            usb: board.cdc,
            // Only vna_rust_main can take the board or these buffers.
            buf: unsafe { &mut *(&raw mut BUFFERS) },
            cursor: 0,
            end: 0,
            needs_delimiter: false,
            sent_in_session: false,
        },
    };
    radio.initialize();
    audio::BoardAudio.start();
    radio
}

#[unsafe(no_mangle)]
extern "C" fn vna_rust_main() -> ! {
    // After the config constructor, only the instrument thread mutates the state.
    let state = unsafe { &mut *(&raw mut T13_APP) };
    let mut radio = boot(state);
    let mut passes = 0u32;
    loop {
        assert!(unsafe { crate::vna_stack_guards() });
        radio.link.sync();
        radio.rocker(state);
        match radio.link.next() {
            Some(Request {
                id,
                operation: Ok(Operation::Hello),
            }) => radio.link.hello(id),
            Some(Request { id, .. }) if radio.wizard.active() => radio.link.error(id, Error::Busy),
            Some(Request {
                id,
                operation: Ok(Operation::CalStatus),
            }) => radio.calibration_status(id, state),
            Some(Request {
                id,
                operation: Ok(Operation::Sweep(grid)),
            }) => radio.scan(state, id, grid),
            Some(Request {
                id,
                operation: Err(err),
            }) => radio.link.error(id, err),
            None if radio.local_running => radio.local_point(state),
            None => radio.system.idle(),
        }
        passes = passes.wrapping_add(1);
        crate::BOOT_HEARTBEAT.store(passes, Ordering::Relaxed);
    }
}
