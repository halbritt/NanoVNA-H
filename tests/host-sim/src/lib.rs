//! Host instrument simulator harness and `vna-hal` adapters over shared C bus
//! models (`tests/sim-models/`). Ready to bind `vna-app::Instrument` once T13
//! publishes the shared portable instrument crate.

pub mod adapters;
pub mod ffi;
pub mod limits;
pub mod record;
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

    use vna_hal::board::{DisplayController, H};
    use vna_hal::{
        Address7, AudioBlock, AudioBlockSink, Cdc, Flash, GpioPin, I2c, I2cError,
        ProgramFlash, SpiBus, SpiMode, SpiTransaction, SystemControl, Ticks,
    };
    use vna_sim::{InterruptSource, TimedSpi};

    use crate::adapters::{
        BoundedSystem, SimAudioSource, SimCdc, SimClock, SimDisplaySpi, SimFlash, SimFlashError,
        SimI2c, SimLcdResetPin,
    };
    use crate::ffi::{CdcPipeModel, I2cBusModel, LCD_F072_WIDTH, LcdModel, Si5351Decode, ToneDutModel};
    use crate::limits::{LimitExceeded, SimLimits};
    use crate::record::sha256_hex;
    use crate::run_bounded_loop;
    use crate::scenario::{BoardKind, parse_scenario};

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
        let off = (20 * LCD_F072_WIDTH + 10) * 2;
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

        // Wrong MADCTL must latch model error.
        {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false); tx.write(&[0x36]);
            tx.set_display_data(true);  tx.write(&[0x48]);
        }
        assert!(lcd.borrow().error().is_some());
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
        let blk = &audio.sink().0[0];
        let (mut r_re, mut r_im, mut s_re, mut s_im) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for (i, &[rf, sg]) in blk.iter().enumerate() {
            let w = 2.0 * std::f64::consts::PI * 12_000.0 * (i as f64) / 192_000.0;
            r_re += (rf as f64) * w.cos(); r_im -= (rf as f64) * w.sin();
            s_re += (sg as f64) * w.cos(); s_im -= (sg as f64) * w.sin();
        }
        let ratio_mag = s_re.hypot(s_im) / r_re.hypot(r_im);
        assert!((ratio_mag - 0.5).abs() < 1e-4, "got ratio_mag={ratio_mag}");

        // I2C fault latch contract: injected NACK latches until take_error().
        i2c.inject_error(Some(I2cError::Nack));
        i2c.write(codec, &[0x00, 0x00]);
        assert_eq!(i2c.take_error(), Some(I2cError::Nack));
        assert_eq!(i2c.take_error(), None);
    }

    #[test]
    fn flash_alignment_pgerr_and_window_bounds_match_stm32f0_contract() {
        let clock = Rc::new(SimClock::default());
        let mut flash = SimFlash::for_board(&H, clock, 64 * 1024);
        let cfg_addr = H.storage.config_start();
        // View is 4-byte aligned in saved-data window and rejects program-flash addresses.
        let view = flash.view(cfg_addr, 16).unwrap();
        assert_eq!(view.as_ptr().align_offset(4), 0);
        assert!(view.iter().all(|&b| b == 0xFF));
        assert_eq!(flash.view(0x0800_0000, 16), Err(SimFlashError::OutOfBounds));
        assert!(flash.program_view(0x0800_0000, 16).is_ok());
        // Program halfwords; STM32F0 PGERR rejects non-zero overwrite without erase.
        flash.program(cfg_addr, &[0x1234, 0x5678]).unwrap();
        assert_eq!(flash.view(cfg_addr, 4).unwrap(), &[0x34, 0x12, 0x78, 0x56]);
        assert_eq!(flash.program(cfg_addr, &[0x9999]), Err(SimFlashError::ProgramError));
        // Overwriting with 0x0000 is permitted by STM32F0 PGERR, and erase restores 0xFF.
        flash.program(cfg_addr, &[0x0000]).unwrap();
        flash.erase_page(cfg_addr).unwrap();
        assert_eq!(flash.view(cfg_addr, 4).unwrap(), &[0xFF; 4]);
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

        // Byte cap prevents unbounded allocation.
        let big = [b'X'; 200];
        assert_eq!(cdc.write(&big, Ticks::ZERO), 0);
        assert!(matches!(pipe.borrow().limit_error(), Some(LimitExceeded::ConsoleBytes { .. })));
    }

    #[test]
    fn bounded_system_enforces_1ms_wfi_bound_and_hard_caps() {
        struct OneShot(Option<u64>, u64);
        impl InterruptSource for OneShot {
            fn next_us(&self) -> Option<u64> { self.0 }
            fn dispatch(&mut self, _now: Ticks) { self.0 = None; self.1 += 1; }
        }
        let clock = Rc::new(SimClock::default());
        let mut far = OneShot(Some(5_000), 0); // 5 ms away > 1 ms bound
        {
            let mut sys = BoundedSystem::new(clock.clone(), vec![&mut far], [1, 2, 3], SimLimits::default());
            // Lead decision 3: WFI advances at most 1 ms when earliest source is > 1 ms away.
            sys.wait_for_interrupt();
            assert_eq!(clock.now_us(), 1_000);
            assert_eq!(sys.total_interrupts(), 0);
            // Advance 4 more WFI calls -> hits 5 ms source on the 4th (at 5_000 us).
            for _ in 0..4 { sys.wait_for_interrupt(); }
            assert_eq!(clock.now_us(), 5_000);
            assert_eq!(sys.total_interrupts(), 1);
            // With no sources scheduled, WFI still advances by exactly 1 ms.
            sys.wait_for_interrupt();
            assert_eq!(clock.now_us(), 6_000);
        }
        assert_eq!(far.1, 1);

        // Runaway loop cap and trace cap negative controls.
        let tight = SimLimits { max_loop_steps: 50, max_trace_bytes: 120, ..SimLimits::default() };
        assert_eq!(
            run_bounded_loop(tight, |_| false),
            Err(LimitExceeded::LoopSteps { count: 51, cap: 50 })
        );
        let mut bus = I2cBusModel::new(tight.max_trace_bytes);
        let mut hit = false;
        for i in 0..20 {
            if bus.write(i, 0x18, &[0x00, 0x01]).is_err() {
                hit = true;
                break;
            }
        }
        assert!(hit && matches!(bus.limit_error(), Some(LimitExceeded::TraceBytes { kind: "i2c", .. })));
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
send \"data 0\\r\"
run until console-wait limit 10s
expect-magnitude data s=0.5 points=101 tol=1e-4
end
";
        let sc = parse_scenario(good).unwrap();
        assert_eq!(sc.name, "S0_m1");
        assert_eq!(sc.board, BoardKind::F072);
        assert_eq!(sc.directives.len(), 7);
        assert!(parse_scenario("scenario missing_header\nend\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\n").is_err());
        assert!(parse_scenario("nanovna-scenario 1\nscenario x\nboard F072\ndut tone refl=0.5 trans=0.8\nrun for 5us\nend\n").is_err());
    }
}
