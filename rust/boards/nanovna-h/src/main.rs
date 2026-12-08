#![no_std]
#![no_main]

mod clocks;
#[path = "../../runtime.rs"]
mod runtime;

use cortex_m_rt::entry;

#[entry]
fn main() -> ! {
    clocks::configure();
    runtime::run(vna_hal::board::H.core_hz)
}
