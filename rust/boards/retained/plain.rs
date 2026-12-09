//! Bring-up loop for the retained ChibiOS main thread.
use super::*;
use vna_hal::{Cdc, SystemControl};
struct Echo {
    byte: u8,
    pending: bool,
    stalled: bool,
    generation: u32,
}
impl Echo {
    fn service(&mut self, cdc: &mut peripherals::Usb) {
        let generation = cdc.generation();
        if generation != self.generation || !cdc.connected() {
            self.generation = generation;
            self.stalled = false;
            self.pending = false;
            return;
        }
        if !self.pending {
            self.pending = cdc.read(core::slice::from_mut(&mut self.byte)) == 1;
        }
        if self.pending {
            let timeout = if self.stalled {
                Ticks::ZERO
            } else {
                Ticks::from_ms(100)
            };
            self.pending = cdc.write(core::slice::from_ref(&self.byte), timeout) == 0;
            self.stalled = self.pending;
        }
    }
}
fn audio(seq: u32, gap: bool, block: &AudioBlock) {
    BOOT_AUDIO.store(
        (seq & 0x7fff) << 16 | u32::from(gap) << 31 | u32::from(block[0][0] as u16),
        Ordering::Relaxed,
    );
}
#[unsafe(no_mangle)]
extern "C" fn vna_rust_main() -> ! {
    unsafe {
        super::vna_start_touch_timer();
        vna_start_console();
        vna_start_audio();
    }
    let mut board = Board::take().unwrap();
    board.set_audio_callback(audio);
    board.i2c.use_working_timing();
    let mut echo = Echo {
        byte: 0,
        pending: false,
        stalled: false,
        generation: board.cdc.generation(),
    };
    let mut seq = 0u32;
    loop {
        assert!(unsafe { vna_stack_guards() });
        #[cfg(feature = "stack-probe")]
        if super::stack_probe::requested() {
            super::stack_probe::run(&mut board);
        }
        echo.service(&mut board.cdc);
        board.system.idle();
        seq = seq.wrapping_add(1);
        BOOT_HEARTBEAT.store(seq, Ordering::Relaxed);
    }
}
