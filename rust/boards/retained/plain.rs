//! Bring-up loop for the retained ChibiOS main thread.
use super::*;
use vna_hal::{Cdc, SystemControl};
struct Echo {
    byte: u8,
    pending: bool,
}
impl Echo {
    fn service(&mut self, cdc: &mut peripherals::Usb) {
        if !cdc.connected() {
            self.pending = false;
            return;
        }
        if !self.pending {
            self.pending = cdc.read(core::slice::from_mut(&mut self.byte)) == Ok(1);
        }
        if self.pending {
            self.pending = cdc.write(core::slice::from_ref(&self.byte)) == Ok(0);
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
    let mut board = Board::take().unwrap();
    board.set_audio_callback(audio);
    let mut echo = Echo {
        byte: 0,
        pending: false,
    };
    let mut seq = 0u32;
    loop {
        assert!(unsafe { vna_stack_guards() });
        #[cfg(feature = "stack-probe")]
        if super::stack_probe::requested() {
            super::stack_probe::modal_wait(&mut board);
        }
        echo.service(&mut board.cdc);
        board.system.idle();
        seq = seq.wrapping_add(1);
        BOOT_HEARTBEAT.store(seq, Ordering::Relaxed);
    }
}
