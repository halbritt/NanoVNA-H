//! Measurement of the proposed single-thread blocking application loop.
use super::*;
unsafe extern "C" {
    fn vna_thread_sleep(ticks: u32);
    fn vna_console_write_bounded(src: *const u8, len: usize, ticks: u32) -> usize;
    fn vna_stream_read(uart: bool, dst: *mut u8, len: usize) -> usize;
    fn vna_cdc_connected() -> bool;
}
static AUDIO_READY: AtomicBool = AtomicBool::new(false);
static INPUT_FLAGS: AtomicU32 = AtomicU32::new(0);
struct Echo {
    byte: u8,
    pending: bool,
}
impl Echo {
    fn service(&mut self) {
        if !unsafe { vna_cdc_connected() } {
            self.pending = false;
            return;
        }
        if !self.pending {
            self.pending = unsafe { vna_stream_read(false, &mut self.byte, 1) } == 1;
        }
        if self.pending {
            self.pending = unsafe { vna_console_write_bounded(&self.byte, 1, 20) } == 0;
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
    AUDIO_SINK.store(audio as *const () as usize, Ordering::Release);
    let mut echo = Echo {
        byte: 0,
        pending: false,
    };
    let mut seq = 0u32;
    loop {
        assert!(unsafe { vna_stack_guards() });
        // The comparison exercises a bounded real ChibiOS delay and a
        // separate bounded audio wait. A missing codec cannot park the loop.
        unsafe { vna_thread_sleep(10) };
        let start = unsafe { vna_ticks() };
        unsafe { vna_arm_alarm(start.wrapping_add(90)) };
        loop {
            echo.service();
            let stop = critical_section::with(|_| {
                let audio = AUDIO_READY.load(Ordering::Acquire);
                if audio {
                    AUDIO_READY.store(false, Ordering::Relaxed);
                }
                if audio || unsafe { vna_timer_ready() || vna_ticks().wrapping_sub(start) >= 90 } {
                    return true;
                }
                if !unsafe { vna_cdc_connected() && vna_io_ready(if echo.pending { 2 } else { 1 }) }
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
#[unsafe(no_mangle)]
extern "C" fn handle_button_interrupt(channel: u16) {
    if channel < 1 || channel > 3 {
        return;
    }
    critical_section::with(|_| {
        INPUT_FLAGS.store(
            INPUT_FLAGS.load(Ordering::Relaxed) | (1 << channel),
            Ordering::Relaxed,
        )
    });
}
#[unsafe(no_mangle)]
extern "C" fn handle_touch_interrupt() {
    unsafe { vna_touch_mask() };
    critical_section::with(|_| {
        INPUT_FLAGS.store(INPUT_FLAGS.load(Ordering::Relaxed) | 1, Ordering::Relaxed)
    });
}
