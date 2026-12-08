//! Bring-up loop for the retained ChibiOS main thread.
use super::*;
use vna_hal::Cdc;
static AUDIO_READY: AtomicBool = AtomicBool::new(false);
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
    AUDIO_READY.store(true, Ordering::Release);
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
        board.clock.delay_us(100);
        let start = unsafe { vna_ticks() };
        unsafe { vna_arm_alarm(start.wrapping_add(90)) };
        loop {
            echo.service(&mut board.cdc);
            let stop = critical_section::with(|_| {
                let audio = AUDIO_READY.load(Ordering::Acquire);
                if audio {
                    AUDIO_READY.store(false, Ordering::Relaxed);
                }
                if audio || unsafe { vna_timer_ready() || vna_ticks().wrapping_sub(start) >= 90 } {
                    return true;
                }
                if !(board.cdc.connected()
                    && unsafe { vna_io_ready(if echo.pending { 2 } else { 1 }) })
                {
                    cortex_m::asm::dsb();
                    cortex_m::asm::wfi();
                }
                false
            });
            if stop {
                break;
            }
        }
        seq = seq.wrapping_add(1);
        BOOT_HEARTBEAT.store(seq, Ordering::Relaxed);
    }
}
