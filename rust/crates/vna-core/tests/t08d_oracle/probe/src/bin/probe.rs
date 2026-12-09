//! One case of check.py: the instrument state and operations arrive as words in
//! INPUT with up to four data sets in DATA; the events go to OUTPUT.
#![no_std]
#![no_main]

#[path = "../../../world.rs"]
mod world;

use core::panic::PanicInfo;
use vna_core::fmt::Arg;
use world::{Bench, Log, Op, Setup, Word};

#[unsafe(no_mangle)]
static mut INPUT: [u32; 1024] = [0; 1024];
#[unsafe(no_mangle)]
static mut DATA: [[[[u32; 2]; 401]; 2]; 4] = [[[[0; 2]; 401]; 2]; 4];
#[unsafe(no_mangle)]
static mut OUTPUT: [u32; 16384] = [0; 16384];

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn p_entry() -> ! {
    loop {}
}

struct Writer {
    out: &'static mut [u32],
    used: usize,
}

impl Writer {
    fn word(&mut self, word: u32) {
        self.out[self.used] = word;
        self.used += 1;
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.word(bytes.len() as u32);
        for &byte in bytes {
            self.word(u32::from(byte));
        }
    }
}

impl Log for Writer {
    fn accepted(&mut self, accepted: bool) {
        self.word(1);
        self.word(u32::from(accepted));
    }
    fn moved(&mut self, marker: i8, index: u16) {
        self.word(2);
        self.word(i32::from(marker) as u32);
        self.word(u32::from(index));
    }
    fn rect(&mut self, cells: [i32; 4]) {
        self.word(3);
        for cell in cells {
            self.word(cell as u32);
        }
    }
    fn markmap(&mut self) {
        self.word(4);
    }
    fn memory(&mut self, mode: u8, header: Option<&[u8]>, words: &[Word]) {
        self.word(5);
        self.word(u32::from(mode));
        match header {
            Some(header) => {
                self.word(1);
                self.bytes(header);
            }
            None => self.word(0),
        }
        self.word(words.len() as u32);
        for word in words {
            let (float, value) = match *word {
                Word::Int(v) => (0, v),
                Word::Float(v) => (1, v.to_bits()),
            };
            self.word(float);
            self.word(value);
        }
    }
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]) {
        self.word(6);
        self.word(x as u32);
        self.word(y as u32);
        self.bytes(pattern);
        self.word(args.len() as u32);
        for arg in args {
            let (kind, value) = match *arg {
                Arg::Float(v) => (0, v.to_bits()),
                Arg::Signed(v) => (1, v as u32),
                Arg::Unsigned(v) => (2, v),
                Arg::Char(v) => (3, u32::from(v)),
                // measure.c passes no string: check.py rejects the kind.
                Arg::Str(_) | Arg::NullStr => (4, 0),
            };
            self.word(kind);
            self.word(value);
        }
    }
}

/// Returns the number of OUTPUT words. A 0 word ends each operation's events.
#[unsafe(no_mangle)]
pub extern "C" fn p_run() -> u32 {
    // SAFETY: the emulator calls this once at a time and nothing else runs.
    let (input, data, out) = unsafe {
        (
            &*(&raw const INPUT),
            &*(&raw const DATA),
            &mut *(&raw mut OUTPUT),
        )
    };
    let setup = Setup {
        h4: input[0] != 0,
        points: input[1] as u16,
        f0: input[2],
        f1: input[3],
        time: input[4] != 0,
        active: input[5] as i8,
        vf: input[6] as u8,
        r: f32::from_bits(input[7]),
        length: f32::from_bits(input[8]),
        markers: core::array::from_fn(|i| (input[9 + 2 * i] as u16, input[10 + 2 * i])),
    };
    let points = usize::from(setup.points);
    let set = |k: usize| [&data[k][0][..points], &data[k][1][..points]];
    let mut bench = Bench::new(setup, set(0));
    let mut log = Writer { out, used: 0 };
    for op in input[25..].chunks_exact(3) {
        let (a, b) = (op[1], op[2]);
        let op = match op[0] {
            1 => Op::Mode(a as u8),
            2 => Op::Flag(a as u8),
            3 => Op::Prepare,
            4 => Op::Draw(a as i32, b as i32),
            5 => Op::Marker(a as u16, b),
            6 => Op::Data(set(a as usize)),
            7 => Op::Time(a != 0),
            _ => break,
        };
        bench.step(op, &mut log);
        log.word(0);
    }
    log.used as u32
}
