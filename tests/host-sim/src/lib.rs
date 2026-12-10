//! Host instrument simulator harness and `vna-hal` adapters over shared C bus
//! models (`tests/sim-models/`). Ready to bind `vna-app::Instrument` once T13
//! publishes the shared portable instrument crate.

pub mod adapters;
pub mod ffi;
pub mod lcd_st7796s;
pub mod limits;
pub mod record;
#[cfg(feature = "instrument")]
pub mod runner;
pub mod scenario;

/// Run a bounded stepping loop up to `limits.max_loop_steps`, returning an
/// explicit `LimitExceeded` error instead of spinning indefinitely.
pub fn run_bounded_loop<F>(limits: limits::SimLimits, mut step_fn: F) -> Result<u64, limits::LimitExceeded>
where
    F: FnMut(u64) -> bool,
{
    for step in 1..=limits.max_loop_steps {
        if step_fn(step) {
            return Ok(step);
        }
    }
    Err(limits::LimitExceeded::LoopSteps {
        count: limits.max_loop_steps + 1,
        cap: limits.max_loop_steps,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use vna_hal::board::{DisplayController, H, H4};
    use vna_hal::{
        Address7, AudioBlock, AudioBlockSink, Cdc, Flash, GpioPin, I2c, I2cError, Monotonic,
        ProgramFlash, SpiBus, SpiMode, SpiTransaction, SystemControl, Ticks, Uart,
    };
    use vna_sim::{InterruptSource, TimedSpi};

    use crate::adapters::{
        BoundedSystem, SimAudioSource, SimCdc, SimClock, SimDisplaySpi, SimFlash, SimFlashError,
        SimI2c, SimLcdResetPin, SimScheduler, SimUart,
    };
    use crate::ffi::{CdcPipeModel, I2cBusModel, LcdModel, Si5351Decode, ToneDutModel};
    use crate::limits::{LimitExceeded, SimLimits, catch_sim_abort};
    use crate::record::sha256_hex;
    use crate::run_bounded_loop;
    use crate::scenario::{BoardKind, Directive, parse_scenario};

    #[test]
    fn lcd_ili9341_caset_raset_ramwr_ramrd_and_madctl_datasheet_facts() {
        let clock = Rc::new(SimClock::default());
        let lcd = Rc::new(RefCell::new(LcdModel::new(Some(0x28), 1024 * 1024)));
        let raw_spi = SimDisplaySpi::new(lcd.clone(), clock.clone());
        let mut spi = TimedSpi::new(raw_spi, clock.virtual_clock(), &H);
        let mut reset = SimLcdResetPin::new(lcd.clone());

        // Hardware reset pulse + MADCTL=0x28 + CASET 10..11 + RASET 20..20 + RAMWR 2 pixels.
        reset.set_high(false);
        reset.set_high(true);
        {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false); tx.write(&[0x36]);
            tx.set_display_data(true);  tx.write(&[0x28]);
            tx.set_display_data(false); tx.write(&[0x2A]);
            tx.set_display_data(true);  tx.write(&[0, 10, 0, 11]);
            tx.set_display_data(false); tx.write(&[0x2B]);
            tx.set_display_data(true);  tx.write(&[0, 20, 0, 20]);
            tx.set_display_data(false); tx.write(&[0x2C]);
            tx.set_display_data(true);  tx.fill(0xF800, 1); // pure red (R=0xF8,G=0,B=0)
            tx.fill(0x07E0, 1);                             // pure green (R=0,G=0xFC,B=0)
        }
        assert!(lcd.borrow().error().is_none());
        let fb = lcd.borrow().frame_bytes();
        assert_eq!(fb.len(), lcd.borrow().width() * lcd.borrow().height() * 2);
        let off = (20 * lcd.borrow().width() + 10) * 2;
        assert_eq!(&fb[off..off + 4], &[0xF8, 0x00, 0x07, 0xE0]);

        // RAMRD datasheet fact: 1 dummy byte followed by 3 RGB bytes per pixel.
        let mut readback = [0u8; 7];
        {
            let mut tx = spi.select(SpiMode::DisplayRead(DisplayController::Ili9341));
            tx.set_display_data(false); tx.write(&[0x2E]);
            tx.set_display_data(true);  tx.read(&mut readback);
        }
        assert_eq!(&readback[1..4], &[0xF8, 0x00, 0x00]);
        assert_eq!(&readback[4..7], &[0x00, 0xFC, 0x00]);

        // Fill 64 pixels (128 bytes > 40 us at 24 MHz SPI) so VirtualClock advances >= 4 ticks.
        {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false); tx.write(&[0x2A]);
            tx.set_display_data(true);  tx.write(&[0, 0, 0, 63]);
            tx.set_display_data(false); tx.write(&[0x2B]);
            tx.set_display_data(true);  tx.write(&[0, 0, 0, 0]);
            tx.set_display_data(false); tx.write(&[0x2C]);
            tx.set_display_data(true);  tx.fill(0x001F, 64);
        }
        assert!(clock.now_us() >= 40, "TimedSpi must charge wire time to VirtualClock");

        // Wrong MADCTL must immediately abort via SimAbort(ModelError) and latch C error (F3).
        let madctl_abort = catch_sim_abort(|| {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false); tx.write(&[0x36]);
            tx.set_display_data(true);  tx.write(&[0x48]);
        });
        assert!(matches!(madctl_abort, Err(LimitExceeded::ModelError { model: "lcd_ili9341", .. })));
        assert!(lcd.borrow().error().is_some());
    }

    #[test]
    fn lcd_st7796s_480x320_ramwr_ramrd_16bit_and_madctl_facts() {
        let clock = Rc::new(SimClock::default());
        let lcd = Rc::new(RefCell::new(LcdModel::new_st7796s(Some(0x28), 1024 * 1024)));
        let raw_spi = SimDisplaySpi::new(lcd.clone(), clock.clone());
        let mut spi = TimedSpi::new(raw_spi, clock.virtual_clock(), &H4);
        let mut reset = SimLcdResetPin::new(lcd.clone());

        assert_eq!(lcd.borrow().width(), 480);
        assert_eq!(lcd.borrow().height(), 320);

        // Write pixels strictly outside F072's 320x240 bounds: x=478..479, y=319.
        reset.set_high(false);
        reset.set_high(true);
        {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false); tx.write(&[0x36]);
            tx.set_display_data(true);  tx.write(&[0x28]);
            tx.set_display_data(false); tx.write(&[0x2A]);
            tx.set_display_data(true);  tx.write(&[0x01, 0xDE, 0x01, 0xDF]); // x=478..479
            tx.set_display_data(false); tx.write(&[0x2B]);
            tx.set_display_data(true);  tx.write(&[0x01, 0x3F, 0x01, 0x3F]); // y=319..319
            tx.set_display_data(false); tx.write(&[0x2C]);
            tx.set_display_data(true);  tx.fill(0xF800, 1);
            tx.fill(0x07E0, 1);
        }
        assert!(lcd.borrow().error().is_none());
        let fb = lcd.borrow().frame_bytes();
        assert_eq!(fb.len(), 480 * 320 * 2);
        let off = (319 * 480 + 478) * 2;
        assert_eq!(&fb[off..off + 4], &[0xF8, 0x00, 0x07, 0xE0]);

        // ST7796S RAMRD datasheet fact: 1 dummy byte + 2 raw RGB565 bytes per pixel.
        let mut readback = [0u8; 5];
        {
            let mut tx = spi.select(SpiMode::DisplayRead(DisplayController::St7796s));
            tx.set_display_data(false); tx.write(&[0x2E]);
            tx.set_display_data(true);  tx.read(&mut readback);
        }
        assert_eq!(&readback[1..5], &[0xF8, 0x00, 0x07, 0xE0]);

        // Wrong MADCTL must abort via SimAbort(ModelError).
        let madctl_abort = catch_sim_abort(|| {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false); tx.write(&[0x36]);
            tx.set_display_data(true);  tx.write(&[0x48]);
        });
        assert!(matches!(madctl_abort, Err(LimitExceeded::ModelError { model: "lcd_st7796s", .. })));
        assert!(lcd.borrow().error().is_some());

        // Trace cap abort must fire without partial trace lines.
        let tiny_lcd = Rc::new(RefCell::new(LcdModel::new_st7796s(Some(0x28), 8)));
        let mut tiny_spi = SimDisplaySpi::new(tiny_lcd, clock);
        let cap_abort = catch_sim_abort(|| {
            let mut tx = tiny_spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false); tx.write(&[0x36]);
            tx.set_display_data(true);  tx.write(&[0x28]);
            tx.set_display_data(false); tx.write(&[0x01]);
        });
        assert!(matches!(cap_abort, Err(LimitExceeded::TraceBytes { kind: "lcd", .. })));
    }

    #[test]
    fn i2c_codec_si5351_and_tone_dut_recover_amplitude_and_phase() {
        let clock = Rc::new(SimClock::default());
        let i2c_bus = Rc::new(RefCell::new(I2cBusModel::new(1024 * 1024)));
        let si5351 = Rc::new(RefCell::new(Si5351Decode::new(26_000_000)));
        let mut i2c = SimI2c::new(i2c_bus.clone(), si5351.clone(), clock.clone());

        // Codec (0x18): page 1, reg 0x37 = 0x04 (IN3R -> input 0 reflection).
        let codec = Address7::new(0x18).unwrap();
        i2c.write(codec, &[0x00, 0x01]);
        i2c.write(codec, &[0x37, 0x04]);
        assert_eq!(i2c.take_error(), None);
        assert_eq!(i2c_bus.borrow().codec_input(), 0);

        // Si5351 (0x60): PLLA = 26 MHz * 32 = 832 MHz, MS1 = 832 (1 MHz TX),
        // MS0 = 832 MHz / 1.012 MHz = 822 + 138/1012 (1.012 MHz LO, IF = 12 kHz).
        let synth = Address7::new(0x60).unwrap();
        i2c.write(synth, &[3, 0xF8]); // enable CLK0..2
        // PLLA: a=32, b=0, c=1 -> P1=3584 (0x0E00), P2=0, P3=1
        i2c.write(synth, &[26, 0x00, 0x01, 0x00, 0x0E, 0x00, 0x00, 0x00, 0x00]);
        // MS1 (reg 50): a=832, b=0, c=1 -> P1=105984 (0x19E00), P2=0, P3=1
        i2c.write(synth, &[50, 0x00, 0x01, 0x01, 0x9E, 0x00, 0x00, 0x00, 0x00]);
        // MS0 (reg 42): a=822, b=136, c=1012 (832000 - 822*1012 = 136) -> q=17, r=204 (0xCC), P1=104721 (0x19911)
        i2c.write(synth, &[42, 0x03, 0xF4, 0x01, 0x99, 0x11, 0x00, 0x00, 0xCC]);
        i2c.write(synth, &[16, 0x0C, 0x4C]); // CLK0 & CLK1 on PLLA MS
        assert_eq!(i2c.take_error(), None);
        let vna = si5351.borrow().vna();
        assert!(vna.valid && vna.mul_tx == 1 && vna.mul_lo == 1);
        assert!((vna.rf_hz - 1_000_000.0).abs() < 1.0);
        assert!((vna.if_hz - 12_000.0).abs() < 1.0);

        // Drive 1 audio block via SimAudioSource and check DFT magnitude == 0.5, phase == -1.0 rad.
        struct Capture(Vec<AudioBlock>);
        impl AudioBlockSink for Capture {
            fn samples(&mut self, _seq: u32, _disc: bool, block: &AudioBlock) {
                self.0.push(*block);
            }
        }
        let dut = ToneDutModel { refl_mag: 0.5, trans_mag: 0.8 };
        let mut audio = SimAudioSource::new(dut, i2c_bus.clone(), si5351.clone(), Capture(Vec::new()));
        audio.dispatch(Ticks(25));
        assert_eq!(audio.sink().0.len(), 1);
        let dft_ratio = |blk: &AudioBlock| -> (f64, f64) {
            let (mut r_re, mut r_im, mut s_re, mut s_im) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for (i, &[rf, sg]) in blk.iter().enumerate() {
                let w = 2.0 * std::f64::consts::PI * 12_000.0 * (i as f64) / 192_000.0;
                r_re += (rf as f64) * w.cos(); r_im -= (rf as f64) * w.sin();
                s_re += (sg as f64) * w.cos(); s_im -= (sg as f64) * w.sin();
            }
            let rr = r_re * r_re + r_im * r_im;
            ((s_re * r_re + s_im * r_im) / rr, (s_im * r_re - s_re * r_im) / rr)
        };
        let (re_pos, im_pos) = dft_ratio(&audio.sink().0[0]);
        let ratio_mag = re_pos.hypot(im_pos);
        assert!((ratio_mag - 0.5).abs() < 1e-4, "got ratio_mag={ratio_mag}");
        assert!(im_pos < -0.3, "expected negative Im(Gamma) for +12kHz IF, got {im_pos}");

        // F4: low-side LO (LO = RF - 12 kHz, IF = -12 kHz) must conjugate Im(Gamma),
        // NOT produce blocks bit-identical to +12 kHz!
        // MS0 = 832 MHz / 0.988 MHz = 842 + 104/988 -> a=842, b=104, c=988
        // 128*104/988 = 13 rem 468 (0x1D4), P1 = 128*842 + 13 - 512 = 107277 (0x1A30D).
        i2c.write(synth, &[42, 0x03, 0xDC, 0x01, 0xA3, 0x0D, 0x00, 0x01, 0xD4]);
        let vna_neg = si5351.borrow().vna();
        assert!(vna_neg.valid && (vna_neg.if_hz + 12_000.0).abs() < 5.0, "got {vna_neg:?}");
        audio.dispatch(Ticks(50));
        let (re_neg, im_neg) = dft_ratio(&audio.sink().0[1]);
        assert!((re_neg - re_pos).abs() < 1e-3 && (im_neg + im_pos).abs() < 1e-3,
            "negative IF must conjugate phase: pos=({re_pos},{im_pos}) neg=({re_neg},{im_neg})");

        // F4: LO == RF (IF == 0) must emit silence (all zeros), never invent 12 kHz tone.
        i2c.write(synth, &[42, 0x00, 0x01, 0x01, 0x9E, 0x00, 0x00, 0x00, 0x00]); // MS0 == MS1 == 832
        audio.dispatch(Ticks(75));
        assert!(audio.sink().0[2].iter().all(|&[l, r]| l == 0 && r == 0), "IF=0 must emit silence");

        // F4: Outputs disabled must emit silence (all zeros).
        i2c.write(synth, &[3, 0xFF]);
        audio.dispatch(Ticks(100));
        assert!(audio.sink().0[3].iter().all(|&[l, r]| l == 0 && r == 0), "disabled Si5351 must emit silence");

        // F6: write_read on 0x60 reads latched Si5351 register; unknown address NACKs.
        let mut reg_out = [0u8; 1];
        i2c.write_read(synth, &[3], &mut reg_out);
        assert_eq!(i2c.take_error(), None);
        assert_eq!(reg_out[0], 0xFF);

        let unknown = Address7::new(0x50).unwrap();
        i2c.write(unknown, &[0x00, 0x01]);
        assert_eq!(i2c.take_error(), Some(I2cError::Nack));

        // I2C fault latch contract: injected NACK latches until take_error().
        i2c.inject_error(Some(I2cError::Nack));
        i2c.write(codec, &[0x00, 0x00]);
        assert_eq!(i2c.take_error(), Some(I2cError::Nack));
        assert_eq!(i2c.take_error(), None);
    }

    #[test]
    fn flash_matches_board_rules_and_pointer_survives_move() {
        let mut flash = SimFlash::for_board(&H);
        // F8: moving SimFlash/FlashModel must leave C backing pointer valid.
        let moved = std::hint::black_box(flash);
        flash = moved;
        let cfg_addr = H.storage.config_start();
        let view = flash.view(cfg_addr, 16).unwrap();
        assert_eq!(view.as_ptr().align_offset(4), 0);
        assert!(view.iter().all(|&b| b == 0xFF));
        assert_eq!(flash.view(0x0800_0000, 16), Err(SimFlashError::OutOfBounds));
        assert!(flash.program_view(0x0800_0000, 16).is_ok());

        // F5: erase_page(0) returns OutOfBounds (never underflow-panics).
        assert_eq!(flash.erase_page(0), Err(SimFlashError::OutOfBounds));
        assert_eq!(flash.erase_page(cfg_addr + 1), Err(SimFlashError::Unaligned));

        // Program halfwords; board rule: identical rewrite -> Ok, 0x0000 over data -> NotErased.
        // R33b C / master 658fa92: flash_model counts programmed halfwords (f->programs += done).
        flash.program(cfg_addr, &[0x1234, 0x5678]).unwrap();
        assert_eq!(flash.view(cfg_addr, 4).unwrap(), &[0x34, 0x12, 0x78, 0x56]);
        assert_eq!(flash.model().programs(), 2);
        assert_eq!(flash.program(cfg_addr, &[0x1234, 0x5678]), Ok(()));
        assert_eq!(flash.model().programs(), 2);
        assert_eq!(flash.program(cfg_addr, &[0x0000]), Err(SimFlashError::NotErased));
        assert_eq!(flash.program(cfg_addr, &[0x9999]), Err(SimFlashError::NotErased));

        // F5: atomic pre-check — [erased, conflicting] must write NOTHING to the first halfword.
        flash.program(cfg_addr + 6, &[0xBEEF]).unwrap();
        assert_eq!(flash.model().programs(), 3);
        assert_eq!(flash.program(cfg_addr + 4, &[0xAAAA, 0x1111]), Err(SimFlashError::NotErased));
        assert_eq!(flash.view(cfg_addr + 4, 2).unwrap(), &[0xFF, 0xFF]);
        assert_eq!(flash.model().programs(), 3);

        flash.erase_page(cfg_addr).unwrap();
        assert_eq!(flash.view(cfg_addr, 4).unwrap(), &[0xFF; 4]);
        assert_eq!(flash.model().erases(), 1);
    }

    #[test]
    fn cdc_generation_stall_and_byte_cap_contract() {
        let clock = Rc::new(SimClock::default());
        let pipe = Rc::new(RefCell::new(CdcPipeModel::new(128)));
        let mut cdc = SimCdc::new(pipe.clone(), clock.clone());
        assert!(cdc.connected());
        let g0 = cdc.generation();
        pipe.borrow_mut().host_send(b"info\r").unwrap();
        let mut buf = [0u8; 8];
        assert_eq!(cdc.read(&mut buf), 5);
        assert_eq!(&buf[..5], b"info\r");
        assert_eq!(cdc.write(b"ch> ", Ticks::from_ms(100)), 4);
        assert_eq!(pipe.borrow().tx_bytes(), b"ch> ");

        // Stall advances clock by timeout and accepts 0 bytes.
        cdc.set_stalled(true);
        let t0 = clock.now_us();
        assert_eq!(cdc.write(b"blocked", Ticks::from_ms(100)), 0);
        assert_eq!(clock.now_us() - t0, 100_000);
        cdc.set_stalled(false);

        // Reconfigure increments generation and drops unread RX.
        pipe.borrow_mut().host_send(b"stale").unwrap();
        cdc.reconfigure();
        assert_ne!(cdc.generation(), g0);
        assert_eq!(cdc.read(&mut buf), 0);

        // F6: scriptable prefix chunking forces caller retry loops on both CDC and UART.
        cdc.set_max_write_chunk(Some(3));
        assert_eq!(cdc.write(b"abcdef", Ticks::ZERO), 3);
        assert_eq!(pipe.borrow().tx_bytes(), b"ch> abc");
        cdc.set_max_write_chunk(None);

        let upipe = Rc::new(RefCell::new(CdcPipeModel::new(128)));
        let mut uart = SimUart::new(upipe.clone());
        uart.set_max_write_chunk(Some(4));
        assert_eq!(uart.write(b"12345678", Ticks::ZERO), 4);
        assert_eq!(upipe.borrow().tx_bytes(), b"1234");

        // F3 + R33b nit: byte cap aborts immediately via SimAbort(ConsoleBytes) with attempted len.
        let big = [b'X'; 200];
        let abort = catch_sim_abort(|| {
            let _ = cdc.write(&big, Ticks::ZERO);
        });
        assert!(matches!(abort, Err(LimitExceeded::ConsoleBytes { attempted: 200, cap: 128, .. })));
    }

    #[test]
    fn bounded_system_enforces_1ms_wfi_delay_audio_and_hard_aborts() {
        struct OneShot(Option<u64>, u64);
        impl InterruptSource for OneShot {
            fn next_us(&self) -> Option<u64> { self.0 }
            fn dispatch(&mut self, _now: Ticks) { self.0 = None; self.1 += 1; }
        }
        let clock = Rc::new(SimClock::default());
        let sched = Rc::new(RefCell::new(SimScheduler::new(SimLimits::default())));
        let far = Rc::new(RefCell::new(OneShot(Some(5_000), 0)));
        sched.borrow_mut().add_source(far.clone());
        let mut sys = BoundedSystem::new(clock.clone(), sched, [1, 2, 3]);
        // Lead decision 3: WFI advances at most 1 ms when earliest source is > 1 ms away.
        sys.wait_for_interrupt();
        assert_eq!(clock.now_us(), 1_000);
        assert_eq!(sys.total_interrupts(), 0);
        for _ in 0..4 { sys.wait_for_interrupt(); }
        assert_eq!(clock.now_us(), 5_000);
        assert_eq!(sys.total_interrupts(), 1);
        sys.wait_for_interrupt();
        assert_eq!(clock.now_us(), 6_000);
        assert_eq!(far.borrow().1, 1);

        // F6: delay(10 ms) must dispatch 40 periodic 250 us audio blocks at their true timestamps
        // DURING delay(), NOT piled up afterwards in 0 us.
        struct AudioTimes(u64, Vec<u64>);
        impl InterruptSource for AudioTimes {
            fn next_us(&self) -> Option<u64> { Some(self.0) }
            fn dispatch(&mut self, now: Ticks) {
                self.1.push(u64::from(now.0) * 10);
                self.0 += 250;
            }
        }
        let clock2 = Rc::new(SimClock::default());
        let sched2 = Rc::new(RefCell::new(SimScheduler::new(SimLimits::default())));
        let aud = Rc::new(RefCell::new(AudioTimes(250, Vec::new())));
        sched2.borrow_mut().add_source(aud.clone());
        let _sys2 = BoundedSystem::new(clock2.clone(), sched2, [1, 2, 3]);
        clock2.delay(Ticks::from_ms(10));
        assert_eq!(clock2.now_us(), 10_000);
        assert_eq!(aud.borrow().1.len(), 40);
        assert_eq!(aud.borrow().1[0], 250);
        assert_eq!(aud.borrow().1[39], 10_000);

        // F3: spinning WFI loop with cap 10 MUST abort at 11 calls, never spin forever;
        // delay() past max_virtual_ticks MUST abort.
        let tight = SimLimits {
            max_loop_steps: 50,
            max_interrupts_per_directive: 10,
            max_virtual_ticks: 1_000,
            max_trace_bytes: 120,
            ..SimLimits::default()
        };
        let clock3 = Rc::new(SimClock::with_limit(tight.max_virtual_ticks));
        let sched3 = Rc::new(RefCell::new(SimScheduler::new(tight)));
        let aud3 = Rc::new(RefCell::new(AudioTimes(250, Vec::new())));
        sched3.borrow_mut().add_source(aud3.clone());
        let mut sys3 = BoundedSystem::new(clock3.clone(), sched3, [1, 2, 3]);
        let mut spins = 0u64;
        let wfi_err = catch_sim_abort(|| {
            while aud3.borrow().1.len() < 20 {
                spins += 1;
                sys3.wait_for_interrupt();
            }
        });
        assert!(matches!(wfi_err, Err(LimitExceeded::Interrupts { count: 11, cap: 10 })));
        assert_eq!(spins, 11);

        let delay_err = catch_sim_abort(|| {
            clock3.delay(Ticks(2_000));
        });
        assert!(matches!(delay_err, Err(LimitExceeded::VirtualTicks { .. })));

        assert_eq!(
            run_bounded_loop(tight, |_| false),
            Err(LimitExceeded::LoopSteps { count: 51, cap: 50 })
        );

        // R33b M2: wall-clock cap aborts loops that poll Monotonic::now() without advancing virtual time.
        let wall_clock = SimClock::default();
        wall_clock.set_wall_timeout_ms(Some(5));
        let wall_err = catch_sim_abort(|| loop {
            let _ = wall_clock.now();
            std::thread::sleep(std::time::Duration::from_millis(1));
        });
        assert!(matches!(wall_err, Err(LimitExceeded::WallClock { cap_ms: 5, .. })));
    }

    #[test]
    fn sha256_and_scenario_parser_checks() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let good = "\
nanovna-scenario 1
scenario S0_m1
board F072
dut tone refl=0.5 trans=0.8
run for 300ms
frame main
send \"info\\r\"
run until console-wait
send \"caf\\xc3\\xa9\\r\"
send \"data 0\\r\"
run until console-wait limit 10s
expect-magnitude data s=0.5 points=101 tol=1e-4
expect-reply \"Config saved\\r\\n\"
expect-flash record at=0x0801f800 size=116 magic=0x434f4e56
expect-flash erased at=0x08018000 size=32768
end
";
        let sc = parse_scenario(good).unwrap();
        assert_eq!(sc.name, "S0_m1");
        assert_eq!(sc.board, BoardKind::F072);
        assert_eq!(sc.directives.len(), 11);
        // F9 + R33b nit: \xHH preserves raw bytes without UTF-8 double-encoding; raw non-ASCII is rejected (matching runner.c:305).
        assert_eq!(
            sc.directives[4],
            Directive::Send { line: 9, bytes: b"caf\xc3\xa9\r".to_vec() }
        );
        assert_eq!(
            sc.directives[8],
            Directive::ExpectReply { line: 13, bytes: b"Config saved\r\n".to_vec() }
        );
        assert_eq!(
            sc.directives[9],
            Directive::ExpectFlashRecord { line: 14, at: 0x0801_f800, size: 116, magic: 0x434f_4e56 }
        );
        assert_eq!(
            sc.directives[10],
            Directive::ExpectFlashErased { line: 15, at: 0x0801_8000, size: 32768 }
        );
        let raw_non_ascii = good.replace("\\xc3\\xa9", "é");
        assert!(parse_scenario(&raw_non_ascii).is_err());
        let tab_send = good.replace("send \"info\\r\"", "send\t\"info\\r\"");
        assert_eq!(parse_scenario(&tab_send).unwrap().directives[2], sc.directives[2]);
        assert!(parse_scenario("scenario missing_header\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for 5us\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nsend \"a\"b\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nsend \"\"\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nframe f\nframe f\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-magnitude data s=0.5 s=0.5 points=1 tol=1e-4\nend\n").is_err());
        // R53d MEDIUM-4: CRLF accepted, bare interior CR and leading '+' on integers rejected.
        let crlf = good.replace('\n', "\r\n");
        assert_eq!(parse_scenario(&crlf).unwrap().directives, sc.directives);
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for 300ms\rframe unexpected\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for +300ms\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-magnitude data s=0.5 points=+1 tol=1e-4\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nexpect-flash erased at=0x08018000 size=+32768\nend\n").is_err());
    }
}
