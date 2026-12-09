// The instrument and plot that the T08d tests put around `vna_core::measure`.
// Shared by `cargo test` (../t08d_measure.rs) and the emulator probe
// (probe/src/bin/probe.rs), so it is no_std. The C side is firmware.py.
//
// It mirrors main.c where the modules depend on it: the frequency grid
// (set_frequencies, getFrequency) and set_marker_index.

use vna_core::fmt::Arg;
use vna_core::measure::{Board, CellText, Instrument, Measure, Mode, Results, active_mode};

/// One word of a result, in the order C keeps it in `measure_memory`.
#[derive(Clone, Copy)]
pub enum Word {
    Int(u32),
    Float(f32),
}

/// Receives what the module did.
pub trait Log {
    fn accepted(&mut self, accepted: bool);
    fn moved(&mut self, marker: i8, index: u16);
    /// `invalidate_rect` in cells, as invalidate_rect_func receives it.
    fn rect(&mut self, cells: [i32; 4]);
    fn markmap(&mut self);
    fn memory(&mut self, mode: u8, header: Option<&[u8]>, words: &[Word]);
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]);
}

#[derive(Clone, Copy)]
pub struct Setup {
    pub h4: bool,
    pub points: u16,
    pub f0: u32,
    pub f1: u32,
    pub time: bool,
    pub active: i8,
    pub vf: u8,
    pub r: f32,
    pub length: f32,
    /// (index, frequency) of each marker.
    pub markers: [(u16, u32); 8],
}

pub enum Op<'a> {
    Mode(u8),
    Flag(u8),
    Prepare,
    Draw(i32, i32),
    /// The user moves the active marker to (index, frequency).
    Marker(u16, u32),
    /// A new sweep: S11 and S21.
    Data([&'a [[u32; 2]]; 2]),
    Time(bool),
}

/// More than one prepare can call set_marker_index: 401 points at most.
const MOVES: usize = 512;

struct World<'a> {
    setup: Setup,
    data: [&'a [[u32; 2]]; 2],
    mode: u8,
    moves: [(i8, u16); MOVES],
    moved: usize,
}

impl Instrument for World<'_> {
    fn measure_mode(&self) -> u8 {
        self.mode
    }
    fn set_measure_mode(&mut self, mode: u8) {
        self.mode = mode;
    }
    fn time_domain(&self) -> bool {
        self.setup.time
    }
    fn sweep_points(&self) -> u16 {
        self.setup.points
    }
    fn sweep_range(&self) -> (u32, u32) {
        (self.setup.f0, self.setup.f1)
    }
    fn frequency(&self, index: u16) -> u32 {
        // The module promises to stay inside the sweep.
        assert!(index < self.setup.points);
        let steps = u32::from(self.setup.points) - 1;
        let span = self.setup.f1.wrapping_sub(self.setup.f0);
        let (index, delta, error) = (u32::from(index), span / steps, span % steps);
        self.setup
            .f0
            .wrapping_add(delta.wrapping_mul(index))
            .wrapping_add((steps / 2 + error * index) / steps)
    }
    fn frequency_step(&self) -> u32 {
        self.setup.f1.wrapping_sub(self.setup.f0) / (u32::from(self.setup.points) - 1)
    }
    fn sample(&self, channel: usize, index: u16) -> [f32; 2] {
        // The module promises to stay inside the sweep.
        assert!(index < self.setup.points);
        self.data[channel][usize::from(index)].map(f32::from_bits)
    }
    fn active_marker(&self) -> i8 {
        self.setup.active
    }
    fn marker_index(&self, marker: i8) -> u16 {
        // Panics for a number outside 0..8, which the module promises not to ask.
        self.setup.markers[marker as usize].0
    }
    fn marker_frequency(&self, marker: i8) -> u32 {
        self.setup.markers.get(marker as usize).map_or(0, |m| m.1)
    }
    fn set_marker_index(&mut self, marker: i8, index: u16) {
        self.moves[self.moved] = (marker, index);
        self.moved += 1;
        if marker == -1 || index >= self.setup.points {
            return;
        }
        let frequency = self.frequency(index);
        self.setup.markers[marker as usize] = (index, frequency);
    }
    fn measure_resistance(&self) -> f32 {
        self.setup.r
    }
    fn velocity_factor(&self) -> u8 {
        self.setup.vf
    }
}

struct Printer<'a, L>(&'a mut L);

impl<L: Log> CellText for Printer<'_, L> {
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]) {
        self.0.print(x, y, pattern, args);
    }
}

pub struct Bench<'a> {
    world: World<'a>,
    measure: Measure,
    board: Board,
}

impl<'a> Bench<'a> {
    pub fn new(setup: Setup, data: [&'a [[u32; 2]]; 2]) -> Self {
        let mut measure = Measure::new();
        measure.cable_length = setup.length;
        Self {
            board: if setup.h4 { Board::H4 } else { Board::H },
            world: World {
                setup,
                data,
                mode: 0,
                moves: [(0, 0); MOVES],
                moved: 0,
            },
            measure,
        }
    }

    pub fn step<L: Log>(&mut self, op: Op<'a>, log: &mut L) {
        match op {
            Op::Mode(mode) => {
                let accepted = self.measure.set_mode(&mut self.world, mode);
                log.accepted(accepted);
            }
            Op::Flag(flag) => self.measure.set_flag(flag),
            Op::Prepare => {
                self.world.moved = 0;
                let redraw = self.measure.prepare(&mut self.world, &self.board);
                for &(marker, index) in &self.world.moves[..self.world.moved] {
                    log.moved(marker, index);
                }
                if let Some(area) = redraw.area(&self.board.layout) {
                    log.rect(area.map(|pixels| pixels / 32));
                }
                if redraw.markers {
                    log.markmap();
                }
                self.memory(log);
            }
            Op::Draw(x0, y0) => {
                // As the plot passes its printer: a trait object.
                let printer: &mut dyn CellText = &mut Printer(log);
                self.measure.draw(&self.world, printer, &self.board, x0, y0);
            }
            Op::Marker(index, frequency) => {
                let active = self.world.setup.active as usize;
                if let Some(marker) = self.world.setup.markers.get_mut(active) {
                    *marker = (index, frequency);
                }
            }
            Op::Data(data) => self.world.data = data,
            Op::Time(time) => self.world.setup.time = time,
        }
    }

    /// The result the active module would draw from, in C's layout.
    fn memory<L: Log>(&self, log: &mut L) {
        let Some(mode) = active_mode(&self.world) else {
            return;
        };
        let mut words = [Word::Int(0); 19];
        let mut header = None;
        let mut n = 0;
        let mut push = |word| {
            words[n] = word;
            n += 1;
        };
        let results = *self.measure.results();
        match mode {
            Mode::None => return,
            Mode::LcMatch => {
                let r = match results {
                    Results::LcMatch(r) => r,
                    _ => Default::default(),
                };
                push(Word::Int(r.hz));
                push(Word::Float(r.r0));
                for s in r.solutions {
                    push(Word::Float(s.xps));
                    push(Word::Float(s.xs));
                    push(Word::Float(s.xpl));
                }
                push(Word::Int(u32::from(r.count as u16)));
            }
            Mode::ShuntLc | Mode::SeriesLc | Mode::SeriesXtal => {
                let r = match results {
                    Results::Series(r) => r,
                    _ => Default::default(),
                };
                header = Some(r.header());
                push(Word::Int(r.freq));
                push(Word::Int(r.freq1));
                push(Word::Int(r.df));
                for value in [r.l, r.c, r.c1, r.r, r.q] {
                    push(Word::Float(value));
                }
            }
            Mode::Filter => {
                let r = match results {
                    Results::Filter(r) => r,
                    _ => Default::default(),
                };
                push(Word::Float(r.fmax));
                push(Word::Float(r.vmax));
                for pass in [r.lo_pass, r.hi_pass] {
                    for value in pass.f {
                        push(Word::Float(value));
                    }
                    push(Word::Float(pass.decade));
                    push(Word::Float(pass.octave));
                }
                for value in [r.f_center, r.bw_3db, r.bw_6db, r.q] {
                    push(Word::Float(value));
                }
            }
            Mode::Cable => {
                let r = match results {
                    Results::Cable(r) => r,
                    _ => Default::default(),
                };
                // C's `loss` and `C0` are never written.
                for value in [r.freq, r.r, r.len, 0.0, r.mloss, r.vf, 0.0, r.a, r.b, r.c] {
                    push(Word::Float(value));
                }
            }
            Mode::Resonance => {
                let r = match results {
                    Results::Resonances(r) => r,
                    _ => Default::default(),
                };
                for entry in r.data {
                    push(Word::Int(entry.f));
                    push(Word::Float(entry.r));
                    push(Word::Float(entry.x));
                }
                push(Word::Int(u32::from(r.count)));
            }
        }
        log.memory(self.world.mode, header, &words[..n]);
    }
}
