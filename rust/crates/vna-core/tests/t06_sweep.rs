//! Author differential check of the sweep against main.c, compiled for the host
//! (`src/sweep/oracle.c`) from the pinned copy of the C baseline that
//! `rust/checks/c-baseline` prints. Expected values come from the C program.
//! Both sides run the same script under the same model of time, audio blocks,
//! driver calls and inputs; the model is described in the oracle.
//!
//! One difference from C is by design (docs/rust-port/DECISION.md, "Idle
//! wait"). A paused pass of the C loop waits for one interrupt. The Rust pass
//! sleeps for `IDLE_WAIT`, or does not sleep when a request or a command waits.
//! For such a pass the time and the number of waits are not compared with C.
//! They are checked against that rule, and the script then sets one time on
//! both sides (`settime`).
//!
//! The audio clock runs throughout the script. A wait for an interrupt also
//! ends after 1 ms without one; `stopped_audio_keeps_the_console` covers that
//! with written expectations, because the model of C has one thread.
//!
//! The host program gets the C math (`vna_math.c`) for the electrical delay,
//! the S21 offset and smoothing. It follows the source order of the float
//! operations and the firmware does not, so those samples are compared within
//! `TOLERANCE`; `t06_process.rs` holds the same behaviour bit for bit against
//! the firmware. The geometric mean of the smoothing is compared here on
//! uncalibrated samples only: it magnifies a last-bit difference of its inputs
//! without bound near a zero. The host build of the C math is given a copy of
//! `vna_math.c` with the H's bit-reversal table corrected, as Rust transforms.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use vna_core::app::{AppState, H_DEFAULT_CONFIG, H4_DEFAULT_CONFIG, PlotHooks, Stimulus};
use vna_core::app::{props_mode, sweep_mode, vna_mode};
use vna_core::cal::{Grid, Sample, Standard};
use vna_core::storage::{Config, H_POINTS, H4_POINTS, Trace};
use vna_core::sweep::{self, Accumulator, Acquisition, Frontend, Instrument};
use vna_hal::AudioBlock;

/// `LCD_GRID_COLOR` and `LCD_SWEEP_LINE_COLOR`, nanovna.h:1232 and 1247.
const GRID_COLOR: u16 = 2;
const SWEEP_LINE_COLOR: u16 = 17;
/// An audio half buffer completes every 250 us (48 frames at 192 kHz).
const BLOCK_TICKS: u32 = 25;
/// `IDLE_WAIT`, 1 ms (DECISION.md, "Idle wait").
const IDLE_WAIT: u32 = 100;
/// An input with this bit in its `at` arrives with the last block of the n-th
/// acquisition that completes in a wait. Without it, with the n-th wait.
const AT_LAST_BLOCK: u32 = 0x8000_0000;
/// The most waits and the longest call trace of one operation. The largest
/// operation of the script has about 220,000 waits and a trace of 12 KiB (both
/// on F303). A sweep that does not end fails here.
const WAIT_LIMIT: u32 = 2_000_000;
/// A wait for an interrupt ends after 1 ms without one
/// (`SystemControl::wait_for_interrupt`).
const WAIT_BOUND: u32 = 100;
const TRACE_LIMIT: usize = 1 << 20;
/// `OP_CONSOLE`, nanovna.h:1473.
const OP_CONSOLE: u8 = 4;
/// `SWEEP_ENABLE | SWEEP_ONCE`, nanovna.h:414–415: the loop starts a sweep.
const SWEEP_DUE: u32 = 3;

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The first acquisition of a sweep starts one tick late.
    StartDelay,
    /// One audio block in 4,000 does not reach the gate.
    LostBlock,
    /// An operation request becomes visible one wait later.
    LateRequest,
    /// The progress line is one pixel too wide for the plot.
    PlotWidth,
    /// The synthesizer reports band 0 for every frequency.
    Harmonic,
    /// An input that arrives during the idle wait of a paused pass is not
    /// served by that pass.
    IdleInputLate,
    /// An input that arrives with the last block of an acquisition is seen
    /// one wait later.
    FinalBlockInputLate,
    /// The audio wait reads the console after its test for pending blocks: it
    /// sleeps although the last block arrived while a command ran.
    SleepAfterPoll,
    /// An input that arrives while the audio clock is stopped is seen one
    /// wait later.
    StoppedAudioInputLate,
    /// A measurement runs with both electrical delays 0.1 % longer.
    DelayValue,
    /// A measurement runs with an S21 offset 0.1 % larger.
    OffsetValue,
    /// A measurement smooths with the other mean.
    SmoothMean,
    /// A measurement or a restore transforms with another window.
    Window,
}

/// The DSP of the oracle: sums over the accumulated blocks.
#[derive(Clone, Copy)]
struct Sums {
    measured: i32,
    reference: i32,
}

impl Accumulator for Sums {
    fn reset(&mut self) {
        *self = Sums {
            measured: 0,
            reference: 0,
        };
    }

    fn process(&mut self, block: &AudioBlock) {
        for [reference, measured] in block {
            self.reference += i32::from(*reference);
            self.measured += i32::from(*measured);
        }
    }

    fn gamma(&self) -> Sample {
        [
            self.measured as f32 * (1.0 / 65536.0),
            self.reference as f32 * (1.0 / 65536.0),
        ]
    }
}

/// The drivers, the board and the console of the model. `START` is
/// `DELAY_SWEEP_START` in ticks, `WIDTH` the plot width, `ORIGIN` the x of the
/// plot area (`OFFSETX + CELLOFFSETX`).
struct Port<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> {
    fault: Fault,
    acquisition: Acquisition<Sums>,
    /// The accumulators of the audio interrupt.
    sums: Sums,
    /// False for a board whose audio interrupt does not run: no block arrives.
    audio: bool,
    /// The audio clock stops after the wait `.0` of an operation, for `.1` waits.
    audio_stop: (u32, u32),
    now: u32,
    set_frequency_ticks: u32,
    spurious: u32,
    frequency: u32,
    channel: u32,
    /// Counted in the current operation: waits for an interrupt, idle waits,
    /// acquisitions that completed in a wait, and ticks that direct commands took.
    wakes: u32,
    idles: u32,
    /// Transforms to the time domain in the current operation.
    transforms: u32,
    acquisitions: u32,
    busy_ticks: u32,
    operation: u8,
    late_operation: u8,
    /// A command waits for the loop (`shell_function`, main.c:297).
    queued: bool,
    /// The input queue of the console: commands as (code, argument).
    inbox: Vec<(u32, u32)>,
    /// Inputs that a seeded fault holds back until the next wait starts.
    held: Vec<(u32, u32)>,
    /// A wait has ended and the console was not read since.
    unpolled: bool,
    injected: Vec<(u32, u32, u32)>,
    power_calls: u32,
    power_value: u8,
    trace: String,
    /// What the run exercised: inputs that arrived in an idle wait, polls
    /// of the audio wait in which the last block arrived, and changes of the
    /// S21 offset or a delay while an acquisition was in progress.
    idle_inputs: u32,
    completed_in_poll: u32,
    settings_in_acquisition: u32,
    /// A console command with a break request arrived with the last block of
    /// an acquisition, and no driver call followed.
    final_block_break: bool,
    /// Counted in the current operation: waits that ended on their bound, and
    /// commands that the poll after such a wait dispatched. The frequency of
    /// the acquisition that the first of these waits belonged to.
    bounded_waits: u32,
    after_bound: bool,
    served_after_bound: u32,
    stalled_frequency: u32,
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16>
    Port<POINTS, START, WIDTH, ORIGIN>
{
    fn new(fault: Fault) -> Self {
        Self {
            fault,
            acquisition: Acquisition::new(Sums {
                measured: 0,
                reference: 0,
            }),
            sums: Sums {
                measured: 0,
                reference: 0,
            },
            audio: true,
            audio_stop: (0, 0),
            now: 0xffff_f000,
            set_frequency_ticks: 30,
            spurious: 0,
            frequency: 0,
            channel: 0,
            wakes: 0,
            idles: 0,
            transforms: 0,
            acquisitions: 0,
            busy_ticks: 0,
            operation: 0,
            late_operation: 0,
            queued: false,
            inbox: Vec::new(),
            held: Vec::new(),
            unpolled: false,
            injected: Vec::new(),
            power_calls: 0,
            power_value: 0,
            trace: String::new(),
            idle_inputs: 0,
            completed_in_poll: 0,
            settings_in_acquisition: 0,
            final_block_break: false,
            bounded_waits: 0,
            after_bound: false,
            served_after_bound: 0,
            stalled_frequency: 0,
        }
    }

    fn set_power(&mut self, app: &mut AppState<POINTS>, value: u8) {
        if let Some(value) = app.set_power(value) {
            self.power_calls += 1;
            self.power_value = value;
        }
    }

    fn request(&mut self, operation: u8) {
        if self.fault == Fault::LateRequest {
            self.late_operation |= operation;
        } else {
            self.operation |= operation;
        }
    }

    /// The tick counter wraps, so intervals are computed, not times compared.
    fn ticks_to_block(&self) -> u32 {
        (self.now / BLOCK_TICKS + 1)
            .wrapping_mul(BLOCK_TICKS)
            .wrapping_sub(self.now)
    }

    /// The audio interrupt for the half buffer that completes now.
    fn deliver_block(&mut self) {
        // As the C handler: nothing to do while no acquisition is armed.
        if !self.audio || self.acquisition.pending() == 0 {
            return;
        }
        let serial = self.now / BLOCK_TICKS;
        let mut block: AudioBlock = [[0; 2]; 48];
        for (i, frame) in block.iter_mut().enumerate() {
            let i = i as u32;
            let reference = 512 + ((serial.wrapping_mul(5) + i * 3) & 0x3ff);
            let measured = ((self.frequency >> 4)
                .wrapping_add(self.channel * 977)
                .wrapping_add(serial.wrapping_mul(13))
                .wrapping_add(i * 7))
                & 0x7ff;
            *frame = [reference as i16, (measured as i32 - 1024) as i16];
        }
        if self.fault == Fault::LostBlock && serial % 4_000 == 3_999 {
            return;
        }
        self.acquisition.block(&mut self.sums, self.now, &block);
    }

    /// Let time pass. Each block of the interval reaches the gate at its time.
    fn advance(&mut self, mut ticks: u32) {
        loop {
            let step = self.ticks_to_block();
            if step > ticks {
                break;
            }
            self.now = self.now.wrapping_add(step);
            self.deliver_block();
            ticks -= step;
        }
        self.now = self.now.wrapping_add(ticks);
    }

    /// An input interrupt sets its request bit at once (ui.c:66). A console
    /// command waits in the input queue for the next service point.
    fn input(&mut self, code: u32, argument: u32) {
        if code == 0 {
            self.request(argument as u8);
        } else {
            self.inbox.push((code, argument));
        }
    }

    /// What a seeded fault held back reaches the instrument when the next wait starts.
    fn release(&mut self) {
        self.operation |= core::mem::take(&mut self.late_operation);
        for (code, argument) in core::mem::take(&mut self.held) {
            self.input(code, argument);
        }
    }

    /// The inputs of the script that arrive with the interrupt that ends the
    /// current wait. Returns their number.
    fn arrive(&mut self, last_block: bool, hold: bool) -> u32 {
        let ordinal = self.wakes + self.idles;
        let mut count = 0;
        for index in 0..self.injected.len() {
            let (at, code, argument) = self.injected[index];
            let due = if at & AT_LAST_BLOCK != 0 {
                last_block && at == AT_LAST_BLOCK | self.acquisitions
            } else {
                at == ordinal
            };
            if !due {
                continue;
            }
            count += 1;
            if last_block && (code == 3 || code == 6) {
                self.final_block_break = true;
            }
            if hold {
                self.held.push((code, argument));
            } else {
                self.input(code, argument);
            }
        }
        count
    }

    /// What the C console thread does with a line (main.c:3471). It runs a
    /// command without `CMD_WAIT_MUTEX` itself (`bandwidth`, `pause`, `power`;
    /// main.c:3168–3230) and stores one that has it for the loop, with
    /// `OP_CONSOLE` for `CMD_BREAK_SWEEP` (main.c:3486). Code 7 is a direct
    /// command that takes time, as one with much output does. Code 8 is a
    /// stored command without `CMD_BREAK_SWEEP` (`data`, `offset`, `gain`).
    fn run_command(&mut self, app: &mut AppState<POINTS>, code: u32, argument: u32) {
        match code {
            2 => app.set_bandwidth(argument as u16),
            3 => {
                self.request(OP_CONSOLE);
                app.pause_sweep();
            }
            5 => self.set_power(app, argument as u8),
            6 => {
                self.request(OP_CONSOLE);
                self.queued = true;
            }
            7 => {
                self.busy_ticks += argument;
                self.advance(argument);
            }
            8 => self.queued = true,
            // `s21offset` and `edelay`, direct commands (main.c:3225-3226).
            9 => {
                let offset = f32::from_bits(argument);
                self.settings_in_acquisition += u32::from(
                    self.acquisition.pending() != 0 && app.props.transmission_offset != offset,
                );
                app.set_s21_offset(offset);
            }
            10 | 11 => {
                let channel = code as usize - 10;
                let delay = f32::from_bits(argument);
                self.settings_in_acquisition += u32::from(
                    self.acquisition.pending() != 0 && app.props.electrical_delay[channel] != delay,
                );
                app.set_electrical_delay(channel, delay);
            }
            other => panic!("unknown input {other}"),
        }
    }
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> PlotHooks
    for Port<POINTS, START, WIDTH, ORIGIN>
{
    fn update_grid(&mut self, _start: u32, _stop: u32) {}
    fn request_to_draw_marker(&mut self, _traces: &[Trace; 4], _index: u16) {}
    fn trace_defaults(&self, _kind: u8) -> (f32, f32) {
        (0.0, 1.0)
    }
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> Instrument<POINTS>
    for Port<POINTS, START, WIDTH, ORIGIN>
{
    type Accumulator = Sums;
    const SWEEP_START_DELAY: u32 = START;
    const CHANNEL_CHANGE_DELAY: u32 = 20;
    const PLOT_WIDTH: u16 = WIDTH;

    fn acquisition(&self) -> &Acquisition<Sums> {
        &self.acquisition
    }

    fn now(&self) -> u32 {
        self.now
    }

    fn operation_requested(&mut self) -> bool {
        assert!(!self.unpolled, "a request test that does not follow a poll");
        self.operation != 0
    }

    fn set_frequency(&mut self, hz: u32, power: u8) -> u32 {
        assert!(self.trace.len() < TRACE_LIMIT, "a sweep that does not end");
        write!(self.trace, " f{hz},{power}").unwrap();
        self.final_block_break = false;
        self.advance(self.set_frequency_ticks + hz % 7);
        let delay = if hz == self.frequency {
            20
        } else {
            10 + (hz >> 7) % 400
        };
        self.frequency = hz;
        delay
    }

    fn harmonic_level(&self, hz: u32) -> u32 {
        if self.fault == Fault::Harmonic {
            0
        } else {
            hz / 250_000_000
        }
    }

    fn select_channel(&mut self, channel: u8) {
        write!(self.trace, " c{channel}").unwrap();
        self.final_block_break = false;
        self.advance(3);
        self.channel = u32::from(channel);
    }

    fn scanning(&mut self, active: bool) {
        if active {
            write!(self.trace, " l0 b{SWEEP_LINE_COLOR}").unwrap();
        } else {
            self.trace.push_str(" l1");
        }
    }

    fn draw_progress(&mut self, _: &mut AppState<POINTS>, from: u16, width: u16) {
        write!(self.trace, " r{},0,{width},1", ORIGIN + from).unwrap();
    }

    fn erase_progress(&mut self, _: &mut AppState<POINTS>, width: u16) {
        write!(self.trace, " b{GRID_COLOR} r{ORIGIN},0,{width},1").unwrap();
    }

    fn poll_console(&mut self, app: &mut AppState<POINTS>) -> bool {
        self.unpolled = false;
        let pending = self.acquisition.pending() != 0;
        // While a command waits for the loop the console reads nothing.
        while !self.queued && !self.inbox.is_empty() {
            let (code, argument) = self.inbox.remove(0);
            self.run_command(app, code, argument);
            self.served_after_bound += u32::from(self.after_bound);
        }
        self.after_bound = false;
        if pending && self.acquisition.pending() == 0 {
            self.completed_in_poll += 1;
            if self.fault == Fault::SleepAfterPoll {
                self.wakes += 1;
                self.advance(self.ticks_to_block());
            }
        }
        self.queued
    }

    fn wait_for_interrupt(&mut self) {
        assert!(
            self.acquisition.pending() != 0,
            "a wait for an interrupt with no block pending"
        );
        self.release();
        self.unpolled = true;
        self.wakes += 1;
        assert!(self.wakes < WAIT_LIMIT, "an audio wait that does not end");
        let (after, waits) = self.audio_stop;
        if !self.audio || (self.wakes > after && self.wakes - after <= waits) {
            // No audio interrupt comes: the wait ends on its bound, and no
            // block was delivered in it.
            if self.bounded_waits == 0 {
                self.stalled_frequency = self.frequency;
            }
            let audio = core::mem::replace(&mut self.audio, false);
            self.advance(WAIT_BOUND);
            self.audio = audio;
            self.bounded_waits += 1;
            self.after_bound = true;
            self.arrive(false, self.fault == Fault::StoppedAudioInputLate);
            return;
        }
        // Every `spurious`-th return is for another interrupt, 7 ticks later.
        let ticks = if self.spurious != 0 && self.wakes.is_multiple_of(self.spurious) {
            7
        } else {
            self.ticks_to_block()
        };
        self.advance(ticks);
        let last_block = self.acquisition.pending() == 0;
        if last_block {
            self.acquisitions += 1;
        }
        let hold = last_block && self.fault == Fault::FinalBlockInputLate;
        self.arrive(last_block, hold);
    }

    fn idle(&mut self) {
        self.release();
        self.unpolled = true;
        self.idles += 1;
        self.advance(IDLE_WAIT);
        self.idle_inputs += self.arrive(false, self.fault == Fault::IdleInputLate);
    }
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> Frontend<POINTS>
    for Port<POINTS, START, WIDTH, ORIGIN>
{
    fn transform_domain(&mut self, app: &mut AppState<POINTS>, mask: u16) {
        self.transforms += 1;
        let app: &mut dyn std::any::Any = app;
        if let Some(app) = app.downcast_mut::<AppState<H_POINTS>>() {
            sweep::transform_domain(app, mask, &mut [[f32::NAN; 2]; 256]);
        } else if let Some(app) = app.downcast_mut::<AppState<H4_POINTS>>() {
            sweep::transform_domain(app, mask, &mut [[f32::NAN; 2]; 512]);
        } else {
            panic!("no board has {POINTS} points");
        }
    }

    fn run_console_commands(&mut self, app: &mut AppState<POINTS>) {
        assert!(
            !self.unpolled,
            "the queued commands run after a wait without a poll"
        );
        if core::mem::take(&mut self.queued) {
            write!(self.trace, " K{}", app.sweep_mode()).unwrap();
        }
    }

    fn ui_process(&mut self, app: &mut AppState<POINTS>) {
        write!(self.trace, " U{},{}", app.sweep_mode(), self.operation).unwrap();
        self.operation = 0;
    }

    fn request_battery_redraw(&mut self, _app: &mut AppState<POINTS>) {
        self.trace.push_str(" B");
    }

    fn draw_all(&mut self, app: &mut AppState<POINTS>) {
        let capture = app.capture_flags();
        write!(self.trace, " D{},{capture}", app.take_redraw_requests()).unwrap();
    }
}

type Op = (&'static str, u32, u32, u32);

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn below(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }

    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u32) as usize]
    }
}

/// `CALSTAT_*`, nanovna.h: the five standards, then ES, ER, ET, APPLY,
/// INTERPOLATED and ENHANCED_RESPONSE.
const CALSTAT_APPLY: u32 = 1 << 8;
const CALSTAT_ENHANCED_RESPONSE: u32 = 1 << 10;

/// Whether the model can take one more input in an operation. An input
/// interrupt (code 0) can always arrive. While a command waits for the loop the
/// C console thread is blocked (main.c:3489), so no console command follows a
/// stored one; the oracle has no such thread and would run it. `stored` says
/// that a command can wait since an earlier operation.
fn admissible(inputs: &[(u32, u32, u32)], stored: bool, at: u32, code: u32) -> bool {
    if code == 0 {
        return true;
    }
    if stored {
        return false;
    }
    let stores = |code: u32| code == 6 || code == 8;
    // Only waits of one kind have an order that the script knows.
    let before = |early: u32, late: u32| (early | late) & AT_LAST_BLOCK == 0 && early < late;
    inputs.iter().all(|&(other_at, other, _)| {
        if other == 0 {
            true
        } else if stores(code) {
            !stores(other) && before(other_at, at)
        } else {
            !stores(other) || before(at, other_at)
        }
    })
}

/// The cases that review R14 asked for, each compared with C like the rest.
fn targeted() -> Vec<Op> {
    let last = |acquisition: u32| AT_LAST_BLOCK | acquisition;
    let mut ops: Vec<Op> = vec![
        ("boot", 0, 0, 0),
        ("nomarkers", 0, 0, 0),
        ("points", 21, 0, 0),
        ("pause", 0, 0, 0),
    ];
    let mut time = 0;
    let mut pass = |ops: &mut Vec<Op>, before: &[Op]| {
        ops.extend_from_slice(before);
        ops.push(("loop", 0, 0, 0));
        time += 10_007;
        ops.push(("settime", time, 0, 0));
    };
    // 1. A paused pass. Its input arrives during the wait, not before it: the
    // lever, a command for the loop with and without a break request, the
    // direct commands `power`, `bandwidth` and `pause`, and one that takes time.
    pass(&mut ops, &[]);
    for (code, argument) in [(0, 1), (6, 0), (8, 0), (5, 3), (2, 9), (3, 0), (7, 130)] {
        pass(&mut ops, &[("inject", 1, code, argument)]);
    }
    // A request or a stored command from before the pass: it does not sleep.
    pass(&mut ops, &[("inject", 1, 0, 2), ("sweep", 0, 3, 0)]);
    pass(&mut ops, &[("inject", 1, 8, 0), ("sweep", 0, 1, 0)]);
    // 2. A direct command takes the time in which the last block arrives
    // (7 blocks for each acquisition), early in an acquisition and late.
    ops.push(("rawbw", 5, 0, 0));
    pass(&mut ops, &[("inject", 2, 7, 1_000), ("once", 0, 0, 0)]);
    pass(
        &mut ops,
        &[
            ("inject", 3, 7, 60),
            ("inject", 30, 7, 49),
            ("inject", last(5), 7, 30),
            ("once", 0, 0, 0),
        ],
    );
    // 3. A break request arrives with the last block of a point: a command for
    // the loop, `pause` and the lever. The second acquisition ends point 0.
    ops.push(("rawbw", 0, 0, 0));
    pass(&mut ops, &[("inject", last(2), 6, 0), ("once", 0, 0, 0)]);
    pass(&mut ops, &[("inject", last(2), 3, 0), ("once", 0, 0, 0)]);
    pass(&mut ops, &[("inject", last(4), 0, 1), ("once", 0, 0, 0)]);
    // With the last block of the first channel: the point is completed first.
    pass(&mut ops, &[("inject", last(1), 6, 0), ("once", 0, 0, 0)]);
    pass(&mut ops, &[("resume", 0, 0, 0), ("inject", last(6), 6, 0)]);
    // 4. The direct commands `s21offset` and `edelay` during a sweep: they have
    // no CMD_WAIT_MUTEX (main.c:3225-3226). A sweep keeps the offset that it
    // began with (main.c:1297) and reads a delay when it stores a point
    // (main.c:1349 for S11, main.c:1354 for S21). Each changes with the last
    // block of the 21st acquisition, the first channel of point 10 of 21.
    ops.push(("s21", 6.0_f32.to_bits(), 0, 0));
    ops.push(("edelay", 0, 2.5e-10_f32.to_bits(), 0));
    ops.push(("edelay", 1, (-1.0e-9_f32).to_bits(), 0));
    for (code, value) in [(9, -20.0_f32), (10, 4.7e-8), (11, 3.0e-9)] {
        ops.push(("inject", last(21), code, value.to_bits()));
        ops.push(("sweep", 0, 31, 0));
    }
    ops
}

/// Smoothing with the geometric mean on samples that are equal on both sides:
/// no calibration, delay or offset.
fn geometric() -> Vec<Op> {
    let mut ops: Vec<Op> = vec![
        ("boot", 0, 0, 0),
        ("nomarkers", 0, 0, 0),
        ("points", 21, 0, 0),
        ("arith", 0, 0, 0),
    ];
    for (time, factor) in [1, 2, 3, 8, 0].into_iter().enumerate() {
        ops.extend_from_slice(&[
            ("smooth", factor, 0, 0),
            ("resume", 0, 0, 0),
            ("loop", 0, 0, 0),
            ("settime", 20_000 * time as u32 + 1, 0, 0),
        ]);
    }
    ops
}

fn script(points: u32, seed: u64, rounds: usize) -> Vec<Op> {
    let mut rng = Rng(seed);
    let grids = [
        (50_000, 900_000_000, 101),
        (1_000_000, 30_000_000, 51),
        (100_000_000, 1_200_000_000, 21),
        (240_000_000, 260_000_000, points),
    ];
    let mut ops: Vec<Op> = vec![
        ("boot", 0, 0, 0),
        ("nomarkers", 0, 0, 0),
        ("points", 31, 0, 0),
        ("arith", 1, 0, 0),
    ];
    // A command can wait for the loop since an earlier operation.
    let mut stored = false;
    for _ in 0..rounds {
        // Setup.
        for _ in 0..rng.below(3) {
            let op: Op = match rng.below(26) {
                0..=2 => (
                    "points",
                    rng.pick(&[21, 22, 31, 51, 101, points]).min(points),
                    0,
                    0,
                ),
                3 => (
                    "freq",
                    rng.below(5),
                    rng.pick(&[50_000, 1_000_000, 249_000_000, 251_000_000, 900_000_000, 0]),
                    0,
                ),
                4 => {
                    let (start, _, _) = rng.pick(&grids);
                    ("freq", 0, start, 0)
                }
                5 => {
                    let (_, stop, _) = rng.pick(&grids);
                    ("freq", 1, stop, 0)
                }
                6..=7 => (
                    "rawbw",
                    rng.pick(&[0, 0, 1, 2, 3, 5, 11, 39, 40, 131]),
                    0,
                    0,
                ),
                8 => ("model", rng.below(120), rng.pick(&[0, 0, 2, 3, 7, 50]), 0),
                9..=10 => {
                    let status = rng.pick(&[
                        0,
                        CALSTAT_APPLY,
                        CALSTAT_APPLY,
                        CALSTAT_APPLY | CALSTAT_ENHANCED_RESPONSE,
                        CALSTAT_ENHANCED_RESPONSE,
                    ]);
                    ("calfill", rng.next(), status, 0)
                }
                11 => {
                    let (start, stop, count) = rng.pick(&grids);
                    ("calgrid", start, stop, count.min(points))
                }
                12 => ("update", 0, 0, 0),
                13 => (rng.pick(&["pause", "resume", "once", "once"]), 0, 0, 0),
                14 => ("power", rng.pick(&[0, 1, 3, 255]), 0, 0),
                15 => (rng.pick(&["invalidate", "import", "restore"]), 0, 0, 0),
                16 => {
                    let delay = rng.pick(&[0.0_f32, 0.0, 2.5e-10, -1.0e-9, 4.7e-8]);
                    ("edelay", rng.below(2), delay.to_bits(), 0)
                }
                17 => {
                    let offset = rng.pick(&[0.0_f32, 0.0, -20.0, -1.0, 6.0, 30.0]);
                    ("s21", offset.to_bits(), 0, 0)
                }
                18..=19 | 24..=25 => ("smooth", rng.pick(&[0, 1, 2, 3, 8]), 0, 0),
                // TD_FUNC and TD_WINDOW, also the codes that no menu sets.
                20..=21 => ("tdmode", rng.below(16) << 1, 0, 0),
                _ => ("domain", rng.below(2), 0, 0),
            };
            ops.push(op);
        }
        // The measurement, and the inputs that arrive during it. Choice 19 measures nothing.
        let choice = rng.below(21);
        let mut inputs: Vec<(u32, u32, u32)> = Vec::new();
        for _ in 0..rng.pick(&[0, 1, 1, 2, 2, 3]) {
            let (code, argument) = match rng.below(20) {
                0..=4 => (0, rng.pick(&[1, 2, 4])),
                5..=6 => (2, rng.pick(&[0, 3, 39, 60])),
                7 => (3, 0),
                8 => (5, rng.pick(&[0, 2, 255])),
                9..=10 => (6, 0),
                11 => (8, 0),
                12..=15 => (7, rng.pick(&[1, 10, 24, 25, 60, 300, 2_000])),
                16..=17 => (9, rng.pick(&[0.0_f32, -20.0, -1.0, 6.0, 30.0]).to_bits()),
                _ => (
                    10 + rng.below(2),
                    rng.pick(&[0.0_f32, 2.5e-10, -1.0e-9, 4.7e-8]).to_bits(),
                ),
            };
            // A paused pass has one wait. A break command often comes with
            // the last block of an early acquisition.
            let at = match rng.below(8) {
                _ if choice < 8 && rng.below(3) == 0 => 1,
                _ if (code == 3 || code == 6) && rng.below(2) == 0 => {
                    AT_LAST_BLOCK | (1 + rng.below(12))
                }
                0..=1 => 1 + rng.below(4),
                2 => 1 + rng.below(40),
                3..=4 => 1 + rng.below(1_500),
                5..=6 => AT_LAST_BLOCK | (1 + rng.below(8)),
                _ => AT_LAST_BLOCK | (1 + rng.below(200)),
            };
            if choice != 19 && admissible(&inputs, stored, at, code) {
                inputs.push((at, code, argument));
                ops.push(("inject", at, code, argument));
            }
        }
        // Half of the loop steps start from a running sweep, a quarter from a paused one.
        if choice < 8 {
            match rng.below(4) {
                0..=1 => ops.push(("resume", 0, 0, 0)),
                2 => ops.push(("pause", 0, 0, 0)),
                _ => {}
            }
        }
        let op: Op = match choice {
            0..=7 => ("loop", 0, 0, 0),
            8..=9 => (
                "sweep",
                rng.below(2),
                rng.pick(&[
                    0, 1, 2, 3, 3, 0x21, 0x22, 0x23, 0x63, 0x61, 0x62, 0x07, 0x1b, 0x1f, 0x3d, 0x7e,
                ]),
                0,
            ),
            10 => ("reacq", 0, 0, 0),
            11..=12 => ("touch", rng.pick(&[1, 2, 3]), 0, 0),
            13 => {
                // An export of a time display, which restores it (ui.c:2206–2221).
                ops.push(("domain", 1, 0, 0));
                ops.push(("touch", rng.pick(&[1, 2, 3]), 0, 0));
                ("restoredom", 0, 0, 0)
            }
            14..=16 => {
                let (start, stop, count) = if rng.below(3) == 0 {
                    rng.pick(&grids)
                } else {
                    let stop = 1 + rng.below(2_000_000_000);
                    (1 + rng.below(stop), stop, rng.pick(&[1, 2, 21, 40, points]))
                };
                let count = count.min(points);
                if rng.below(3) == 0 {
                    ("scan3", start, stop, count)
                } else {
                    ("scan4", start, stop, count | rng.below(64) << 16)
                }
            }
            17..=18 => ("calc", rng.below(5), 0, 0),
            19 => ("mask", 0, 0, 0),
            _ => ("remeasure", rng.below(2), 0, 0),
        };
        ops.push(op);
        if choice < 8 {
            // The loop ran the stored command. A paused pass takes a different
            // time on each side, so both continue from one time, now and then
            // shortly before the tick counter wraps.
            stored = false;
            let time = if rng.below(8) == 0 {
                0u32.wrapping_sub(1 + rng.below(3_000))
            } else {
                rng.next()
            };
            ops.push(("settime", time, 0, 0));
        } else if inputs.iter().any(|&(_, code, _)| code == 6 || code == 8) {
            stored = true;
        }
    }
    ops
}

/// The calibration terms that the `calfill` operation of the oracle writes.
fn term_value(seed: u32, term: u32, index: u32, part: u32) -> f32 {
    let mut h = seed
        .wrapping_mul(2_654_435_761)
        .wrapping_add(term.wrapping_mul(40_503))
        .wrapping_add(index.wrapping_mul(9_973))
        .wrapping_add(part * 127);
    h ^= h >> 13;
    h = h.wrapping_mul(2_246_822_519);
    h ^= h >> 15;
    // ETERM_ES is 1, ETERM_ER 2 and ETERM_ET 3, nanovna.h:306–310.
    if (term == 2 || term == 3) && part == 0 {
        (h % 1_000) as f32 * (1.0 / 1024.0) + 2.0
    } else if term == 1 {
        ((h % 4_001) as i32 - 2_000) as f32 * (1.0 / 1_048_576.0)
    } else {
        ((h % 4_001) as i32 - 2_000) as f32 * (1.0 / 1024.0)
    }
}

struct Bench<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16> {
    app: Box<AppState<POINTS>>,
    port: Port<POINTS, START, WIDTH, ORIGIN>,
}

impl<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16>
    Bench<POINTS, START, WIDTH, ORIGIN>
{
    fn new(config: &Config, fault: Fault) -> Self {
        let mut app = Box::new(AppState::zeroed());
        app.init(config);
        Self {
            app,
            port: Port::new(fault),
        }
    }

    fn apply(&mut self, (name, a, b, c): Op) -> i64 {
        let Self { app, port } = self;
        port.trace.clear();
        port.wakes = 0;
        port.idles = 0;
        port.acquisitions = 0;
        port.busy_ticks = 0;
        port.final_block_break = false;
        port.bounded_waits = 0;
        port.after_bound = false;
        port.served_after_bound = 0;
        port.transforms = 0;
        let mut result = 0;
        let mut measurement = true;
        let settings = (
            app.props.electrical_delay,
            app.props.transmission_offset,
            app.config.mode,
        );
        let window = app.props.mode;
        // A seeded fault changes a setting for the measurement only.
        let mut seeded = false;
        if matches!(
            name,
            "sweep" | "loop" | "reacq" | "touch" | "scan3" | "scan4" | "restoredom" | "remeasure"
        ) {
            seeded = true;
            match port.fault {
                Fault::Window => app.props.mode ^= props_mode::TD_WINDOW_MINIMUM,
                Fault::DelayValue => {
                    app.props.electrical_delay = settings.0.map(|delay| delay * 1.001);
                }
                Fault::OffsetValue => app.props.transmission_offset *= 1.001,
                Fault::SmoothMean => app.config.mode ^= 1 << vna_mode::SMOOTH,
                _ => seeded = false,
            }
        }
        match name {
            "sweep" => result = i64::from(sweep::sweep(&mut **app, port, a != 0, b as u16)),
            "loop" => sweep::loop_step(&mut **app, port),
            "reacq" => sweep::reacquire_sweep(&mut **app, port),
            "remeasure" => sweep::remeasure_import_grid(&mut **app, port, a != 0),
            "restoredom" => sweep::restore_domain_mode(&mut **app, port),
            "touch" => {
                result = sweep::prepare_touchstone_export(&mut **app, port, a as u8) as i64;
            }
            // cmd_scan, main.c:1606–1643: three arguments measure both channels.
            "scan3" | "scan4" => {
                let outmask = if name == "scan4" { (c >> 16) as u16 } else { 0 };
                let channels = if name == "scan4" {
                    (outmask >> 1) & 3
                } else {
                    3
                };
                let grid = Grid {
                    start: a,
                    stop: b,
                    points: c as u16,
                };
                sweep::scan(&mut **app, port, grid, channels, outmask);
            }
            "calc" => {
                let standard = [
                    Standard::Load,
                    Standard::Open,
                    Standard::Short,
                    Standard::Thru,
                    Standard::Isolation,
                ][a as usize];
                sweep::cal_collect(&mut **app, port, standard);
            }
            _ => measurement = false,
        }
        // A console command that set the offset or a delay during the operation
        // keeps its value, as in C.
        if seeded {
            (
                app.props.electrical_delay,
                app.props.transmission_offset,
                app.config.mode,
                app.props.mode,
            ) = (settings.0, settings.1, settings.2, window);
        }
        if measurement {
            port.injected.clear();
            // Each console command that arrived was read at a service point
            // of the same operation. A seeded fault can hold one back.
            assert!(
                port.inbox.is_empty() || port.fault != Fault::None,
                "{name}: a console command was not read"
            );
            return result;
        }
        match name {
            "settime" => port.now = a,
            // The index of a marker on a new grid depends on the order of the
            // float operations, which t06_state covers with the float options
            // of the firmware build. Here the markers stay outside every grid.
            "nomarkers" => {
                for marker in &mut app.props.markers {
                    marker.index = 1_000;
                    marker.frequency = 0;
                }
            }
            "model" => {
                port.set_frequency_ticks = a;
                port.spurious = b;
            }
            "inject" => port.injected.push((a, b, c)),
            "calfill" => {
                for (term, row) in app.props.calibration_data.iter_mut().enumerate() {
                    for (index, sample) in row.iter_mut().enumerate() {
                        *sample = [
                            term_value(a, term as u32, index as u32, 0),
                            term_value(a, term as u32, index as u32, 1),
                        ];
                    }
                }
                app.props.calibration_status = b as u16;
            }
            "rawbw" => app.config.bandwidth = a as u16,
            "once" => app.set_sweep_mode(sweep_mode::ONCE),
            "domain" => {
                let domain = if a != 0 {
                    props_mode::DOMAIN_TIME
                } else {
                    props_mode::DOMAIN_FREQ
                };
                app.props.mode = (app.props.mode & !props_mode::DOMAIN_MODE) | domain;
            }
            "mask" => result = i64::from(app.sweep_mask()),
            "boot" => {
                app.load_default_properties();
                app.update_frequencies(port);
            }
            "update" => app.update_frequencies(port),
            "freq" => {
                let kind = Stimulus::from_index(a as u16).unwrap();
                app.set_sweep_frequency(port, kind, b);
            }
            "points" => app.set_sweep_points(port, a as u16),
            "edelay" => app.set_electrical_delay(a as usize, f32::from_bits(b)),
            "s21" => app.set_s21_offset(f32::from_bits(a)),
            "smooth" => {
                app.set_smooth_factor(a as u8);
                result = i64::from(app.smooth_factor());
            }
            "tdmode" => {
                let bits = props_mode::TD_FUNC | props_mode::TD_WINDOW;
                app.props.mode = app.props.mode & !bits | a as u16 & bits;
            }
            "arith" => {
                let bit = 1 << vna_mode::SMOOTH;
                app.config.mode = if a != 0 {
                    app.config.mode | bit
                } else {
                    app.config.mode & !bit
                };
            }
            "power" => port.set_power(app, a as u8),
            "pause" => app.pause_sweep(),
            "resume" => app.resume_sweep(port),
            "restore" => result = i64::from(app.restore_sweep_grid(port)),
            "import" => app.mark_imported_sweep(),
            "invalidate" => app.invalidate_sweep_capture(),
            "calgrid" => app.props.set_calibration_grid(Grid {
                start: a,
                stop: b,
                points: c as u16,
            }),
            other => panic!("unknown operation {other}"),
        }
        result
    }

    fn digest(&self, result: i64) -> String {
        let Self { app, port } = self;
        let props = &app.props;
        let calibration = props.calibration_grid();
        format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {},{},{},{} {},{} {} |{}|",
            app.sweep_mode(),
            app.capture_flags(),
            app.sweep_point(),
            props.sweep_points,
            props.sweep_start,
            props.sweep_stop,
            app.config.bandwidth,
            props.power,
            props.calibration_status,
            app.redraw_requests(),
            port.now,
            port.wakes,
            port.operation,
            port.acquisition.pending(),
            u8::from(port.queued),
            calibration.start,
            calibration.stop,
            calibration.points,
            props.calibration_power,
            port.power_calls,
            port.power_value,
            result,
            port.trace,
        )
    }
}

/// The directory of the C baseline. The helper verifies it on every call.
fn c_baseline() -> PathBuf {
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../checks/c-baseline");
    let printed = Command::new(helper).output().unwrap();
    assert!(
        printed.status.success(),
        "{helper} failed: {}",
        String::from_utf8_lossy(&printed.stderr)
    );
    PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end())
}

fn run_oracle(target: &str, ops: &[Op]) -> Vec<String> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let baseline = c_baseline();
    let test_binary = std::env::current_exe().unwrap();
    let executable = test_binary
        .parent()
        .unwrap()
        .join(format!("t06-sweep-oracle-{target}-{}", std::process::id()));
    // docs/rust-port/COMPAT.md, "F072 time-domain FFT": entries 10 to 13 of the
    // nibble table of `reverse_bits` are `3, B, 5, D` in C.
    let math = std::fs::read_to_string(baseline.join("vna_math.c")).unwrap();
    let (wrong, right) = (
        "0x1, 0x9, 0x3, 0xB, 0x5, 0xD",
        "0x1, 0x9, 0x5, 0xD, 0x3, 0xB",
    );
    assert_eq!(math.matches(wrong).count(), 1);
    let corrected = test_binary
        .parent()
        .unwrap()
        .join(format!("t06-sweep-math-{target}-{}.c", std::process::id()));
    std::fs::write(&corrected, math.replace(wrong, right)).unwrap();
    let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    compiler
        .current_dir(&baseline)
        .args([
            "-std=c11",
            "-O2",
            "-ffp-contract=off",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            "-Wno-int-to-pointer-cast",
            // The ABI of the firmware compiler: 1-byte enums and unsigned plain char.
            "-fshort-enums",
            "-funsigned-char",
            "-Itests/host/stubs",
            "-I.",
        ])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(format!("-DORACLE_MATH=\"{}\"", corrected.display()))
        .arg(crate_dir.join("src/sweep/oracle.c"))
        .args(["-lm", "-o"])
        .arg(&executable);
    if target == "F303" {
        compiler.arg("-DNANOVNA_F303");
    }
    let compiled = compiler.output().unwrap();
    // Only the compiler reads it.
    std::fs::remove_file(&corrected).unwrap();
    assert!(
        compiled.status.success(),
        "C oracle did not compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut child = Command::new(&executable)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = String::new();
    for (name, a, b, c) in ops {
        writeln!(input, "{name} {a} {b} {c}").unwrap();
    }
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    std::fs::remove_file(&executable).unwrap();
    assert!(output.status.success(), "C oracle failed");
    let lines: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(lines.len(), ops.len());
    lines
}

/// What a run exercised.
#[derive(Default)]
struct Coverage {
    interrupted: usize,
    completed: usize,
    progress: usize,
    wakes: u64,
    /// Paused passes of the loop, and those that found a request or a command waiting.
    paused: usize,
    paused_waiting: usize,
    /// Inputs that arrived during the idle wait of a paused pass.
    idle_inputs: u32,
    /// Polls of the audio wait in which the last block arrived.
    completed_in_poll: u32,
    /// Changes of the S21 offset or a delay while an acquisition was in progress.
    settings_in_acquisition: u32,
    /// Sweeps that stopped at a point whose last block came with a console
    /// command that asks for the break.
    final_block_breaks: usize,
    /// Completed sweeps with a delay or an offset set, and completed loop
    /// steps that smoothed.
    delayed: usize,
    smoothed: usize,
    /// Transforms to the time domain.
    transforms: usize,
    /// Values that had to equal C bit for bit, and values compared with the tolerance.
    exact: u64,
    near: u64,
    /// The largest difference found, relative to the size of the sample, and
    /// for transformed values relative to the largest value of the array.
    worst: f32,
    worst_transformed: f32,
}

/// A number of the state part of a line, by position.
fn field(line: &str, index: usize) -> u32 {
    line.split(' ').nth(index).unwrap().parse().unwrap()
}

/// A state line without the time (position 10) and the number of waits (11).
fn without_time(line: &str) -> String {
    let mut fields: Vec<&str> = line.splitn(13, ' ').collect();
    fields[10] = "-";
    fields[11] = "-";
    fields.join(" ")
}

/// The calibration arithmetic belongs to `vna_core::cal`, which follows the
/// operation order of the F072 image. The host C program follows the source
/// order, so a corrected sample can differ in its last bits. Such a sample must
/// agree within this fraction of its size (or of 1 when it is smaller). The
/// terms of the script are well conditioned (a small source match), so the
/// difference stays near the rounding of single operations.
const TOLERANCE: f32 = 2e-6;

/// How a value must agree with C. A transformed value takes its rounding from
/// the whole FFT, so its difference is judged against the array's largest value.
#[derive(Clone, Copy, PartialEq)]
enum Class {
    Exact,
    Near,
    Transformed,
}

/// The C values of one array and the class of each.
struct Shadow {
    c: Vec<u32>,
    class: Vec<Class>,
    /// For a transformed value, the largest value of its array when it was
    /// written: later sweeps overwrite the large ones and leave this value, whose
    /// rounding still comes from that transform.
    peak: Vec<f32>,
    rust_before: Vec<u32>,
}

impl Shadow {
    fn new(len: usize) -> Self {
        Self {
            c: vec![0; len],
            class: vec![Class::Exact; len],
            peak: vec![0.0; len],
            rust_before: vec![0; len],
        }
    }

    /// Take the array of a C line: `TAG=` when unchanged, else `TAG:` and hex words.
    fn update(&mut self, field: &str) {
        let Some((_, words)) = field.split_once(':') else {
            assert!(field.ends_with('='), "{field}");
            return;
        };
        assert_eq!(words.len(), self.c.len() * 8);
        for (value, word) in self.c.iter_mut().zip(words.as_bytes().chunks(8)) {
            *value = u32::from_str_radix(core::str::from_utf8(word).unwrap(), 16).unwrap();
        }
    }

    /// Classify the values that this operation changed, then compare all.
    fn check(
        &mut self,
        name: &str,
        rust: &[Sample],
        changed: Class,
        coverage: &mut Coverage,
    ) -> Result<(), String> {
        let rust = rust.as_flattened();
        let peak = self
            .c
            .iter()
            .map(|&word| f32::from_bits(word).abs())
            .fold(1.0, f32::max);
        for (index, value) in rust.iter().enumerate() {
            if value.to_bits() != self.rust_before[index] {
                self.class[index] = changed;
                self.peak[index] = peak;
                self.rust_before[index] = value.to_bits();
            }
        }
        for (index, pair) in rust.chunks(2).enumerate() {
            let c = [
                f32::from_bits(self.c[2 * index]),
                f32::from_bits(self.c[2 * index + 1]),
            ];
            let same = pair[0].to_bits() == c[0].to_bits() && pair[1].to_bits() == c[1].to_bits();
            let class = [self.class[2 * index], self.class[2 * index + 1]];
            if class == [Class::Exact; 2] {
                coverage.exact += 2;
                if !same {
                    return Err(format!(
                        "{name}[{index}]: C {c:?}, Rust {pair:?}, must be equal"
                    ));
                }
                continue;
            }
            coverage.near += 2;
            if same {
                continue;
            }
            let transformed = class.contains(&Class::Transformed);
            let size = if transformed {
                self.peak[2 * index].max(self.peak[2 * index + 1])
            } else {
                c[0].abs().max(c[1].abs()).max(1.0)
            };
            let difference = (pair[0] - c[0]).abs().max((pair[1] - c[1]).abs()) / size;
            if difference > TOLERANCE || difference.is_nan() {
                return Err(format!("{name}[{index}]: C {c:?}, Rust {pair:?}"));
            }
            let worst = if transformed {
                &mut coverage.worst_transformed
            } else {
                &mut coverage.worst
            };
            *worst = worst.max(difference);
        }
        Ok(())
    }
}

fn compare<const POINTS: usize, const START: u32, const WIDTH: u16, const ORIGIN: u16>(
    config: &Config,
    fault: Fault,
    ops: &[Op],
    lines: &[String],
) -> Result<Coverage, String> {
    let mut bench = Bench::<POINTS, START, WIDTH, ORIGIN>::new(config, fault);
    let mut coverage = Coverage::default();
    let mut s11 = Shadow::new(2 * POINTS);
    let mut s21 = Shadow::new(2 * POINTS);
    let mut terms = Shadow::new(10 * POINTS);
    for (step, (op, expected)) in ops.iter().zip(lines).enumerate() {
        // Whether this operation can write a sample that went through float
        // arithmetic: calibration, a delay, an offset or smoothing. A transform
        // is seen where the port makes it.
        let apply = bench.app.props.calibration_status & CALSTAT_APPLY as u16 != 0;
        let delayed = bench.app.sweep_mask() & 0x1c != 0;
        let smoothing = bench.app.smooth_factor() != 0;
        let corrected = match op.0 {
            "sweep" => op.2 & 0x3c != 0,
            "calc" => false,
            // `SCAN_MASK_NO_CALIBRATION`, main.c:1579 and 1622. Delay and
            // offset can still apply.
            "scan4" => (apply && (op.3 >> 16) & 8 == 0) || delayed,
            "loop" => apply || delayed || smoothing,
            "restoredom" => false,
            _ => apply || delayed,
        };
        // The C state before the operation says whether the loop makes a
        // paused pass (main.c:289) and whether a request (position 12) or a
        // stored command (position 14) waits for it.
        let previous = step.checked_sub(1).map(|step| lines[step].as_str());
        let paused = op.0 == "loop" && previous.is_some_and(|line| field(line, 0) & SWEEP_DUE == 0);
        let waiting = previous.is_some_and(|line| field(line, 12) != 0 || field(line, 14) != 0);
        let start = bench.port.now;
        let result = bench.apply(*op);
        let mut actual = bench.digest(result);
        let (state, arrays) = expected.split_at(expected.rfind('|').unwrap() + 1);
        let mut state = state.to_owned();
        let context = |difference: String| format!("step {step} {op:?}\n  {difference}");
        if paused {
            // DECISION.md, "Idle wait": no wait for an interrupt; one sleep of
            // IDLE_WAIT, or none when an input waited already. A direct
            // command that arrived during the sleep adds its own time.
            let port = &bench.port;
            let sleeps = u32::from(!waiting);
            let elapsed = port.now.wrapping_sub(start);
            if port.wakes != 0
                || port.idles != sleeps
                || elapsed != sleeps * IDLE_WAIT + port.busy_ticks
            {
                return Err(context(format!(
                    "a paused pass, input waiting: {waiting}: {} waits for an interrupt, {} idle waits, {elapsed} ticks",
                    port.wakes, port.idles
                )));
            }
            coverage.paused += 1;
            coverage.paused_waiting += usize::from(waiting);
            state = without_time(&state);
            actual = without_time(&actual);
        }
        if actual != state {
            let common = state
                .bytes()
                .zip(actual.bytes())
                .take_while(|(c, rust)| c == rust)
                .count();
            let shorten = |line: &str| {
                let from = line[..common.min(line.len())]
                    .rfind(' ')
                    .unwrap_or(0)
                    .saturating_sub(120);
                let to = (common + 200).min(line.len());
                format!("[{from}..] {}", &line[from..to])
            };
            return Err(context(format!(
                "C:    {}\n  Rust: {}",
                shorten(&state),
                shorten(&actual)
            )));
        }
        let mut fields = arrays.split(' ').skip(1);
        s11.update(fields.next().unwrap());
        s21.update(fields.next().unwrap());
        terms.update(fields.next().unwrap());
        let app = &bench.app;
        let changed = if bench.port.transforms != 0 {
            Class::Transformed
        } else if corrected {
            Class::Near
        } else {
            Class::Exact
        };
        s11.check("S11", &app.measured[0], changed, &mut coverage)
            .map_err(context)?;
        s21.check("S21", &app.measured[1], changed, &mut coverage)
            .map_err(context)?;
        // A collected standard is a copy of a measured array, with its classes.
        if op.0 == "calc" {
            let source = if op.1 < 3 { &s11 } else { &s21 };
            let row = op.1 as usize * 2 * POINTS;
            terms.class[row..row + 2 * POINTS].copy_from_slice(&source.class);
            terms.peak[row..row + 2 * POINTS].copy_from_slice(&source.peak);
            let rust = app.props.calibration_data.as_flattened().as_flattened();
            for (before, value) in terms.rust_before.iter_mut().zip(rust) {
                *before = value.to_bits();
            }
        }
        terms
            .check(
                "CAL",
                app.props.calibration_data.as_flattened(),
                Class::Exact,
                &mut coverage,
            )
            .map_err(context)?;

        // capture_flags hold a channel only after a complete sweep.
        if (op.0 == "loop" || op.0 == "sweep") && state.contains(" l0 ") {
            if field(&state, 1) & 3 != 0 {
                coverage.completed += 1;
                coverage.delayed += usize::from(delayed);
                coverage.smoothed += usize::from(op.0 == "loop" && smoothing);
            } else {
                coverage.interrupted += 1;
                coverage.final_block_breaks += usize::from(bench.port.final_block_break);
            }
        }
        coverage.transforms += bench.port.transforms as usize;
        coverage.progress += usize::from(state.contains(&format!(" b{GRID_COLOR} r")));
        coverage.wakes += u64::from(bench.port.wakes);
    }
    coverage.idle_inputs = bench.port.idle_inputs;
    coverage.completed_in_poll = bench.port.completed_in_poll;
    coverage.settings_in_acquisition = bench.port.settings_in_acquisition;
    Ok(coverage)
}

/// `LATE` and `WIDE` are the start delay and the plot width of two seeded faults.
fn check_board<
    const POINTS: usize,
    const START: u32,
    const LATE: u32,
    const WIDTH: u16,
    const WIDE: u16,
    const ORIGIN: u16,
>(
    target: &str,
    config: &Config,
    seed: u64,
) {
    let mut ops = targeted();
    let cases = ops.len();
    ops.extend(geometric());
    let smoothed = ops.len();
    ops.extend(script(POINTS as u32, seed, 1_300));
    let expected = run_oracle(target, &ops);
    let run = |fault, ops: &[Op]| {
        compare::<POINTS, START, WIDTH, ORIGIN>(config, fault, ops, &expected[..ops.len()])
    };
    let coverage = match run(Fault::None, &ops) {
        Ok(coverage) => coverage,
        Err(difference) => panic!("{target}: {difference}"),
    };
    println!(
        "{target}: {} operations equal to C; {} sweeps completed, {} interrupted, {} with a progress line, {} waits; {} values bit-identical, {} corrected values within {TOLERANCE:e} (largest difference {:e})",
        ops.len(),
        coverage.completed,
        coverage.interrupted,
        coverage.progress,
        coverage.wakes,
        coverage.exact,
        coverage.near,
        coverage.worst
    );
    println!(
        "{target}: {} paused passes, {} of them with an input waiting, {} inputs during the idle wait; {} polls in which the last block arrived; {} breaks on a command that came with the last block of a point",
        coverage.paused,
        coverage.paused_waiting,
        coverage.idle_inputs,
        coverage.completed_in_poll,
        coverage.final_block_breaks
    );
    println!(
        "{target}: {} completed sweeps with a delay or an offset set, {} smoothed, {} transforms (largest difference {:e} of the array's peak); {} changes of the offset or a delay during an acquisition",
        coverage.delayed,
        coverage.smoothed,
        coverage.transforms,
        coverage.worst_transformed,
        coverage.settings_in_acquisition
    );
    assert!(coverage.completed > 100 && coverage.interrupted > 100 && coverage.progress > 100);
    assert!(coverage.delayed > 40 && coverage.smoothed > 20 && coverage.transforms > 60);
    assert!(coverage.settings_in_acquisition > 40);
    assert!(coverage.near > 100_000 && coverage.exact > 1_000_000);
    assert!(coverage.paused > 100 && coverage.paused_waiting > 30 && coverage.idle_inputs > 30);
    assert!(coverage.completed_in_poll > 10 && coverage.final_block_breaks > 8);

    // The cases of review R14 alone, so that each count below is theirs.
    let Ok(alone) = run(Fault::None, &ops[..cases]) else {
        unreachable!()
    };
    assert!(alone.paused == 10 && alone.paused_waiting == 2 && alone.idle_inputs == 7);
    // Four loop steps of the geometric cases smoothed.
    let Ok(geometric) = run(Fault::None, &ops[..smoothed]) else {
        unreachable!()
    };
    assert_eq!(geometric.smoothed, 4);
    assert!(run(Fault::SmoothMean, &ops[..smoothed]).is_err());
    assert!(alone.completed_in_poll >= 1 && alone.final_block_breaks == 3);

    // Negative controls: each seeded fault must be reported as a difference.
    for fault in [
        Fault::LostBlock,
        Fault::LateRequest,
        Fault::Harmonic,
        Fault::DelayValue,
        Fault::OffsetValue,
        Fault::SmoothMean,
        Fault::Window,
    ] {
        assert!(
            run(fault, &ops).is_err(),
            "{target}: a seeded fault passed the comparison"
        );
    }
    assert!(
        compare::<POINTS, LATE, WIDTH, ORIGIN>(config, Fault::StartDelay, &ops, &expected).is_err(),
        "{target}: a late start passed the comparison"
    );
    assert!(
        compare::<POINTS, START, WIDE, ORIGIN>(config, Fault::PlotWidth, &ops, &expected).is_err(),
        "{target}: a wrong plot width passed the comparison"
    );
    // The faults of the wait order must show in the cases that were made for them.
    for fault in [
        Fault::IdleInputLate,
        Fault::FinalBlockInputLate,
        Fault::SleepAfterPoll,
    ] {
        assert!(
            run(fault, &ops[..cases]).is_err(),
            "{target}: a fault of the wait order passed the comparison"
        );
    }
}

/// NanoVNA-H: `DELAY_SWEEP_START` is 500 us (nanovna.h:450), `WIDTH` 300 and
/// `OFFSETX + CELLOFFSETX` 15 (nanovna.h:550–567).
#[test]
fn h_sweep_matches_c() {
    // matrix: ACQ-RANGE H [query,set,effect]
    // matrix: ACQ-SWEEP H [query,set,effect]
    // matrix: UI-BW H [query,set,effect]
    // matrix: UI-STIMULUS H [query,set,effect]
    // matrix: UI-TIME H [effect]
    // matrix: UI-CAL H [effect]
    check_board::<H_POINTS, 50, 51, 300, 301, 15>("F072", &H_DEFAULT_CONFIG, 0x5eed_0720_1357_9bdf);
}

/// NanoVNA-H4: `DELAY_SWEEP_START` is 2000 us (nanovna.h:440), `WIDTH` 455 and
/// `OFFSETX + CELLOFFSETX` 20 (nanovna.h:605–622).
#[test]
fn h4_sweep_matches_c() {
    // matrix: ACQ-RANGE H4 [query,set,effect]
    // matrix: ACQ-SWEEP H4 [query,set,effect]
    // matrix: UI-BW H4 [query,set,effect]
    // matrix: UI-STIMULUS H4 [query,set,effect]
    // matrix: UI-TIME H4 [effect]
    // matrix: UI-CAL H4 [effect]
    check_board::<H4_POINTS, 200, 201, 455, 456, 20>(
        "F303",
        &H4_DEFAULT_CONFIG,
        0x5eed_3030_2468_ace1,
    );
}

/// A paused pass must not depend on an interrupt (DECISION.md, "Idle wait").
/// On this board no interrupt ever comes: no audio block arrives. Each pass
/// sleeps once for `IDLE_WAIT`, never waits for an interrupt, and serves the
/// input that arrived during the sleep. The expected values are written by
/// hand from that rule and from main.c:296–309.
#[test]
fn paused_pass_needs_no_interrupt() {
    let mut bench = Bench::<H_POINTS, 50, 300, 15>::new(&H_DEFAULT_CONFIG, Fault::None);
    bench.port.audio = false;
    bench.apply(("boot", 0, 0, 0));
    bench.apply(("pause", 0, 0, 0));
    // The input, the ticks that its command takes, the request bits that the
    // UI finds, and whether a command runs in the loop.
    let passes = [
        ((0, 1), 0, 1, false),
        ((0, 2), 0, 2, false),
        ((6, 0), 0, OP_CONSOLE, true),
        ((8, 0), 0, 0, true),
        ((3, 0), 0, OP_CONSOLE, false),
        ((7, 130), 130, 0, false),
    ];
    let request = |trace: &str| -> u8 {
        let event = trace.split(' ').find(|event| event.starts_with('U'));
        event.unwrap().split_once(',').unwrap().1.parse().unwrap()
    };
    for ((code, argument), busy, requested, command) in passes {
        let start = bench.port.now;
        bench.apply(("inject", 1, code, argument));
        bench.apply(("loop", 0, 0, 0));
        let port = &bench.port;
        assert_eq!(port.now.wrapping_sub(start), IDLE_WAIT + busy);
        assert_eq!((port.wakes, port.idles), (0, 1));
        assert_eq!(port.trace.contains(" K"), command, "{}", port.trace);
        assert_eq!(request(&port.trace), requested, "{}", port.trace);
    }
    // A request from before the pass is served without a sleep.
    bench.port.request(1);
    let start = bench.port.now;
    bench.apply(("loop", 0, 0, 0));
    assert_eq!((bench.port.now, bench.port.idles), (start, 0));
    assert_eq!(request(&bench.port.trace), 1);
    // A pass without input sleeps once and finds nothing.
    bench.apply(("loop", 0, 0, 0));
    assert_eq!(bench.port.now.wrapping_sub(start), IDLE_WAIT);
    assert_eq!(request(&bench.port.trace), 0);
}

/// The audio clock stops during an acquisition, as with a codec or clock
/// fault. C has no value for the Rust wait here: its sweep thread stays in
/// `DSP_WAIT` (main.c:1225) while its console thread still runs. The expected
/// values are written by hand from that and from the bound of the wait:
/// - a wait without audio ends on its bound, and the sweep waits again;
/// - a command that arrives in such a wait is dispatched by the poll that
///   follows it, so a direct command runs while the audio is stopped;
/// - a break request does not end the acquisition. The sweep ends when the
///   point is complete (main.c:1360), after the audio is back, at the point
///   whose acquisition was stopped.
#[test]
fn stopped_audio_keeps_the_console() {
    // The audio stops after wait 40 of the sweep, for 5 waits. `pause` arrives
    // in the third of them and `power 3` in the last.
    let run = |fault, stop| {
        let mut bench = Bench::<H_POINTS, 50, 300, 15>::new(&H_DEFAULT_CONFIG, fault);
        for op in [
            ("boot", 0, 0, 0),
            ("nomarkers", 0, 0, 0),
            ("points", 21, 0, 0),
        ] {
            bench.apply(op);
        }
        bench.port.audio_stop = stop;
        bench.apply(("inject", 43, 3, 0));
        bench.apply(("inject", 45, 5, 3));
        let complete = bench.apply(("sweep", 1, 3, 0));
        let (app, port) = (&bench.app, &bench.port);
        let stalled_point = app.frequency(app.sweep_point()) == port.stalled_frequency
            && port.frequency == port.stalled_frequency;
        (
            (complete, port.bounded_waits, port.served_after_bound),
            (app.sweep_mode() & sweep_mode::ENABLE, app.props.power),
            (port.power_calls, port.power_value),
            stalled_point,
            app.sweep_point(),
        )
    };
    let stopped = run(Fault::None, (40, 5));
    // Interrupted; five waits on the bound; both commands served in the stop.
    assert_eq!(stopped.0, (0, 5, 2));
    // `pause` and `power 3` took effect, the power at the synthesizer too.
    assert_eq!(stopped.1, (0, 3));
    assert_eq!(stopped.2, (1, 3));
    assert!(stopped.3, "the sweep did not end at the stopped point");
    // The same inputs with the audio running end the sweep at the same point.
    let running = run(Fault::None, (40, 0));
    assert_eq!(running.0, (0, 0, 0));
    assert_eq!((running.1, running.2), (stopped.1, stopped.2));
    assert_eq!(running.4, stopped.4);
    assert!(stopped.4 > 0 && stopped.4 < 20);
    // Control: with each input seen one wait late, the last command is not
    // served before the audio is back.
    assert_eq!(run(Fault::StoppedAudioInputLate, (40, 5)).0, (0, 5, 1));
}

/// C has no check of the calibration grid in `cal_interpolate` (main.c:2206).
/// With no calibration points it reads outside its arrays. With reversed
/// endpoints it corrects every point with the terms of the first or the last
/// calibration point. The Rust sweep differs on purpose and has no C value
/// here: it reads nothing and corrects with the terms of an ideal instrument.
/// Its samples must equal those of the sweep with the correction off, which
/// the comparison with C covers (a zero may differ in its sign). A valid grid
/// is the control: its sweep is corrected.
#[test]
fn invalid_calibration_grid_measures_uncorrected() {
    let run = |mask: u32, grid: Op| {
        let mut bench = Bench::<H_POINTS, 50, 300, 15>::new(&H_DEFAULT_CONFIG, Fault::None);
        for op in [
            ("boot", 0, 0, 0),
            ("points", 21, 0, 0),
            ("calfill", 7, CALSTAT_APPLY, 0),
        ] {
            bench.apply(op);
        }
        bench.apply(grid);
        let complete = bench.apply(("sweep", 0, mask, 0));
        let measured = bench.app.measured.as_flattened().as_flattened().to_vec();
        assert!(measured.iter().all(|value| value.is_finite()));
        (complete, bench.port.now, bench.port.trace.clone(), measured)
    };
    // `SWEEP_APPLY_CALIBRATION | SWEEP_USE_INTERPOLATION`, main.c:1230–1231.
    let interpolated = 3 | 0x20 | 0x40;
    let backwards = ("calgrid", 900_000_000, 50_000, 21);
    let plain = run(3, backwards);
    assert_eq!(plain.0, 1);
    assert!(run(interpolated, backwards) == plain);
    assert!(run(interpolated, ("calgrid", 0, 0, 0)) == plain);
    assert!(run(interpolated, ("calgrid", 50_000, 900_000_000, 21)).3 != plain.3);
}
