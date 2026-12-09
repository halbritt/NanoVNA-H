//! Flash and RAM cost of `vna_core::measure` in one firmware image: the entry
//! points the plot calls, with an instrument and a cell printer the optimizer
//! cannot see into. `../../size.py` adds up what the linker kept.
#![no_std]
#![no_main]

use core::hint::black_box;
use core::panic::PanicInfo;
use vna_core::fmt::Arg;
use vna_core::measure::{Board, CellText, Instrument, Measure};

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn p_entry() -> ! {
    loop {}
}

#[cfg(target_abi = "eabihf")]
const BOARD: Board = Board::H4;
#[cfg(not(target_abi = "eabihf"))]
const BOARD: Board = Board::H;

struct Stub;

macro_rules! stubs {
    ($($name:ident($($arg:ident: $type:ty),*) -> $out:ty = $value:expr;)*) => {$(
        #[inline(never)]
        fn $name(&self, $($arg: $type),*) -> $out {
            $(black_box($arg);)*
            black_box($value)
        }
    )*};
}

impl Instrument for Stub {
    stubs! {
        measure_mode() -> u8 = 0;
        time_domain() -> bool = false;
        sweep_points() -> u16 = 101;
        sweep_range() -> (u32, u32) = (0, 0);
        frequency(i: u16) -> u32 = 0;
        frequency_step() -> u32 = 0;
        sample(c: usize, i: u16) -> [f32; 2] = [0.0, 0.0];
        active_marker() -> i8 = 0;
        marker_index(m: i8) -> u16 = 0;
        marker_frequency(m: i8) -> u32 = 0;
        measure_resistance() -> f32 = 0.0;
        velocity_factor() -> u8 = 0;
    }
    #[inline(never)]
    fn set_measure_mode(&mut self, mode: u8) {
        black_box(mode);
    }
    #[inline(never)]
    fn set_marker_index(&mut self, marker: i8, index: u16) {
        black_box((marker, index));
    }
}

struct Printer;

impl CellText for Printer {
    #[inline(never)]
    fn print(&mut self, x: i32, y: i32, pattern: &[u8], args: &[Arg<'_>]) {
        black_box((x, y, pattern, args));
    }
}

/// The static RAM of the module: this one object.
#[unsafe(no_mangle)]
static mut MEASURE: Measure = Measure::new();

fn measure() -> &'static mut Measure {
    // SAFETY: nothing runs this image.
    unsafe { &mut *(&raw mut MEASURE) }
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_set_mode(mode: u8) -> bool {
    measure().set_mode(&mut Stub, mode)
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_set_flag(flag: u8) {
    measure().set_flag(flag);
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_prepare() {
    black_box(measure().prepare(&mut Stub, &BOARD));
}

#[unsafe(no_mangle)]
pub extern "C" fn sz_draw(x0: i32, y0: i32) {
    // The plot passes its printer as a trait object.
    let printer: &mut dyn CellText = &mut Printer;
    measure().draw(&Stub, black_box(printer), &BOARD, x0, y0);
}
