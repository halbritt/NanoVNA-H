//! CLI driver for nanovna-host-sim (T11).
//! Subcommands:
//!   parse-scenario <FILE>        Validate a `nanovna-scenario 1` file (exit 0 or 2).
//!   decode-i2c-trace <FILE>      Replay 0x60 writes from an i2c.trace through si5351_decode.
//!   cap-control                  Runaway-loop & trace-cap guard negative control (exits 3).
//!   run [--spi-timing timed|zero-tick] [--wall-timeout-ms MS] <SCENARIO> <OUTDIR>
//!                                Execute production `vna-app` against C bus models.

use std::cell::RefCell;
use std::env;
use std::fs;
use std::process::ExitCode;
use std::rc::Rc;

use vna_hal::{Address7, Cdc, I2c, Monotonic, SpiBus, SpiMode, SpiTransaction, SystemControl, Ticks};
use vna_sim::InterruptSource;

use nanovna_host_sim::adapters::{
    BoundedSystem, SimCdc, SimClock, SimDisplaySpi, SimI2c, SimScheduler,
};
use nanovna_host_sim::ffi::{CdcPipeModel, I2cBusModel, LcdModel, Si5351Decode};
use nanovna_host_sim::limits::{LimitExceeded, SimLimits, catch_sim_abort};
use nanovna_host_sim::run_bounded_loop;
use nanovna_host_sim::scenario::{Directive, parse_scenario};

fn hex_bytes(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        use std::fmt::Write;
        let _ = write!(&mut s, "{x:02x}");
    }
    s
}

fn cmd_parse_scenario(path: &str, as_json: bool) -> ExitCode {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("host-sim: read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    match parse_scenario(&text) {
        Ok(sc) => {
            if as_json {
                let mut dirs = Vec::with_capacity(sc.directives.len());
                for d in &sc.directives {
                    let obj = match d {
                        Directive::RunFor { line, ticks } => {
                            format!(r#"{{"kind":"run-for","line":{line},"ticks":{ticks}}}"#)
                        }
                        Directive::RunUntilConsoleWait { line, limit_ticks } => {
                            format!(r#"{{"kind":"run-until-console-wait","line":{line},"limit_ticks":{limit_ticks}}}"#)
                        }
                        Directive::Send { line, bytes } => {
                            format!(r#"{{"kind":"send","line":{line},"bytes_hex":"{}"}}"#, hex_bytes(bytes))
                        }
                        Directive::Frame { line, name } => {
                            format!(r#"{{"kind":"frame","line":{line},"name":"{name}"}}"#)
                        }
                        Directive::ExpectCapture { line } => {
                            format!(r#"{{"kind":"expect-capture","line":{line}}}"#)
                        }
                        Directive::ExpectReply { line, bytes } => {
                            format!(r#"{{"kind":"expect-reply","line":{line},"bytes_hex":"{}"}}"#, hex_bytes(bytes))
                        }
                        Directive::ExpectMagnitudeData { line, mag, points, tol } => {
                            format!(r#"{{"kind":"expect-magnitude-data","line":{line},"s":{mag:?},"points":{points},"tol":{tol:?}}}"#)
                        }
                        Directive::ExpectMagnitudeScan { line, s11, s21, tol } => {
                            let s11_j = s11.map_or_else(|| "null".to_string(), |v| format!("{v:?}"));
                            let s21_j = s21.map_or_else(|| "null".to_string(), |v| format!("{v:?}"));
                            format!(r#"{{"kind":"expect-magnitude-scan","line":{line},"s11":{s11_j},"s21":{s21_j},"tol":{tol:?}}}"#)
                        }
                        Directive::ExpectFlashRecord { line, at, size, magic } => {
                            format!(r#"{{"kind":"expect-flash-record","line":{line},"at":{at},"size":{size},"magic":{magic}}}"#)
                        }
                        Directive::ExpectFlashErased { line, at, size } => {
                            format!(r#"{{"kind":"expect-flash-erased","line":{line},"at":{at},"size":{size}}}"#)
                        }
                    };
                    dirs.push(obj);
                }
                println!(
                    r#"{{"scenario":"{}","board":"{:?}","refl":{:?},"trans":{:?},"directives":[{}]}}"#,
                    sc.name, sc.board, sc.dut.refl, sc.dut.trans, dirs.join(",")
                );
            } else {
                println!(
                    "scenario={} board={:?} refl={} trans={} directives={}",
                    sc.name, sc.board, sc.dut.refl, sc.dut.trans, sc.directives.len()
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("host-sim: {path}: {e}");
            ExitCode::from(2)
        }
    }
}

fn cmd_decode_i2c_trace(path: &str) -> ExitCode {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("host-sim: read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    let mut dec = Si5351Decode::new(26_000_000);
    let mut last_rf_rounded: Option<i64> = None;
    let mut count = 0usize;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let body = line.split('|').next().unwrap_or(line);
        let mut parts = body.split_whitespace();
        let _tick = parts.next();
        if parts.next() != Some("W") || parts.next() != Some("60") {
            continue;
        }
        let mut payload = Vec::new();
        for tok in parts {
            if let Ok(b) = u8::from_str_radix(tok, 16) {
                payload.push(b);
            }
        }
        dec.write(&payload);
        let vna = dec.vna();
        if vna.valid {
            let rounded = vna.rf_hz.round() as i64;
            if last_rf_rounded != Some(rounded) {
                last_rf_rounded = Some(rounded);
                count += 1;
                println!(
                    "point={count} rf_hz={:.2} if_hz={:.2} mul={}/{}",
                    vna.rf_hz, vna.if_hz, vna.mul_tx, vna.mul_lo
                );
            }
        }
    }
    if count == 0 {
        eprintln!("host-sim: no valid Si5351 frequencies decoded from {path}");
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn cmd_cap_control() -> ExitCode {
    let tight = SimLimits {
        max_loop_steps: 25,
        max_interrupts_per_directive: 10,
        max_virtual_ticks: 500,
        max_console_bytes: 64,
        max_trace_bytes: 96,
    };

    // 1. Loop-step cap via run_bounded_loop (aborts on step > 25).
    let e_loop = run_bounded_loop(tight, |_| false);

    // 2. Real spinning `while blocks < 20 { sys.wait_for_interrupt(); }` with cap 10
    //    MUST terminate via SimAbort(Interrupts), never spin forever (R33 F3).
    struct PeriodicAudio {
        next_us: u64,
        blocks: u64,
    }
    impl InterruptSource for PeriodicAudio {
        fn next_us(&self) -> Option<u64> {
            Some(self.next_us)
        }
        fn dispatch(&mut self, _now: Ticks) {
            self.next_us += 250;
            self.blocks += 1;
        }
    }
    let clock = Rc::new(SimClock::with_limit(tight.max_virtual_ticks));
    let sched = Rc::new(RefCell::new(SimScheduler::new(tight)));
    let audio = Rc::new(RefCell::new(PeriodicAudio { next_us: 250, blocks: 0 }));
    sched.borrow_mut().add_source(audio.clone());
    let mut sys = BoundedSystem::new(clock.clone(), sched, [1, 2, 3]);
    let mut wfi_iters = 0u64;
    let e_wfi = catch_sim_abort(|| {
        while audio.borrow().blocks < 20 {
            wfi_iters += 1;
            sys.wait_for_interrupt();
        }
    });

    // 3. SimClock::delay() MUST enforce max_virtual_ticks (R33 F3).
    let delay_clock = Rc::new(SimClock::with_limit(tight.max_virtual_ticks));
    let e_delay = catch_sim_abort(|| {
        delay_clock.delay(Ticks(1_000));
    });

    // 4. SimI2c::write() trace cap MUST abort via SimAbort, never bus fault (R33 F3).
    let i2c_clock = Rc::new(SimClock::default());
    let i2c_bus = Rc::new(RefCell::new(I2cBusModel::new(tight.max_trace_bytes)));
    let si = Rc::new(RefCell::new(Si5351Decode::new(26_000_000)));
    let mut i2c = SimI2c::new(i2c_bus, si, i2c_clock);
    let e_i2c = catch_sim_abort(|| {
        let codec = Address7::new(0x18).unwrap();
        for _ in 0..50 {
            i2c.write(codec, &[0x00, 0x01]);
        }
    });

    // 5. SimDisplaySpi LCD trace cap MUST abort via SimAbort, never SPI fault (R33 F3).
    let lcd_clock = Rc::new(SimClock::default());
    let lcd = Rc::new(RefCell::new(LcdModel::new(None, tight.max_trace_bytes)));
    let mut spi = SimDisplaySpi::new(lcd, lcd_clock);
    let e_lcd = catch_sim_abort(|| {
        for _ in 0..50 {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            tx.set_display_data(false);
            tx.write(&[0x2A]);
            tx.set_display_data(true);
            tx.write(&[0, 0, 0, 10]);
        }
    });

    // 6. SimCdc::write() console cap MUST abort via SimAbort (R33 F3).
    let cdc_clock = Rc::new(SimClock::default());
    let pipe = Rc::new(RefCell::new(CdcPipeModel::new(tight.max_console_bytes)));
    let mut cdc = SimCdc::new(pipe, cdc_clock);
    let e_cdc = catch_sim_abort(|| {
        let chunk = [b'A'; 40];
        for _ in 0..10 {
            let _ = cdc.write(&chunk, Ticks::ZERO);
        }
    });

    // 7. SimClock wall-clock cap MUST abort via SimAbort, and raw_ticks64() MUST
    //    sample the final tick without re-triggering the expired guard (R53 HIGH 1).
    let wall_clock = Rc::new(SimClock::default());
    wall_clock.advance_to_us(12_340);
    wall_clock.set_wall_timeout_ms(Some(1));
    std::thread::sleep(std::time::Duration::from_millis(5));
    let e_wall = catch_sim_abort(|| {
        let _ = wall_clock.now_ticks64();
    });
    let raw_after_wall = wall_clock.raw_ticks64();

    match (e_loop, e_wfi, e_delay, e_i2c, e_lcd, e_cdc, e_wall) {
        (
            Err(e1 @ LimitExceeded::LoopSteps { .. }),
            Err(e2 @ LimitExceeded::Interrupts { .. }),
            Err(e3 @ LimitExceeded::VirtualTicks { .. }),
            Err(e4 @ LimitExceeded::TraceBytes { kind: "i2c", .. }),
            Err(e5 @ LimitExceeded::TraceBytes { kind: "lcd", .. }),
            Err(e6 @ LimitExceeded::ConsoleBytes { .. }),
            Err(e7 @ LimitExceeded::WallClock { .. }),
        ) if wfi_iters <= 12 && raw_after_wall == 1_234 => {
            eprintln!("host-sim cap-control triggered all 7 aborts (wfi_iters={wfi_iters}, raw_tick={raw_after_wall}): {e1}; {e2}; {e3}; {e4}; {e5}; {e6}; {e7}");
            ExitCode::from(3)
        }
        other => {
            eprintln!("host-sim cap-control FAILED (wfi_iters={wfi_iters}, raw_tick={raw_after_wall}): {other:?}");
            ExitCode::SUCCESS
        }
    }
}

fn cmd_run(scenario: &str, out_dir: &str, spi_timing: &str, wall_timeout_ms: Option<u64>) -> ExitCode {
    #[cfg(feature = "instrument")]
    {
        use std::path::Path;
        use nanovna_host_sim::limits::DEFAULT_WALL_TIMEOUT_MS;
        use nanovna_host_sim::runner::{SpiTiming, run_scenario_with_options};
        let timing = match spi_timing {
            "timed" => SpiTiming::Timed,
            "zero-tick" => SpiTiming::ZeroTick,
            other => {
                eprintln!("host-sim: invalid --spi-timing '{other}' (expected 'timed' or 'zero-tick')");
                return ExitCode::from(2);
            }
        };
        let wall = Some(wall_timeout_ms.unwrap_or(DEFAULT_WALL_TIMEOUT_MS));
        match run_scenario_with_options(Path::new(scenario), Path::new(out_dir), timing, wall) {
            Ok(0) => ExitCode::SUCCESS,
            Ok(code) => ExitCode::from(code.clamp(1, 255) as u8),
            Err(e) => {
                eprintln!("host-sim: {e}");
                ExitCode::from(2)
            }
        }
    }
    #[cfg(not(feature = "instrument"))]
    {
        let _ = (out_dir, spi_timing, wall_timeout_ms);
        if cmd_parse_scenario(scenario, false) != ExitCode::SUCCESS {
            return ExitCode::from(2);
        }
        eprintln!(
            "host-sim: scenario {scenario} valid; built without --features instrument (requires rust/crates/vna-app)"
        );
        ExitCode::from(4)
    }
}

fn parse_run_args(rest: &[String]) -> Result<(&str, &str, &str, Option<u64>), String> {
    let mut i = 0usize;
    let mut spi_timing = "timed";
    let mut wall_timeout_ms: Option<u64> = None;
    while i < rest.len() {
        match rest[i].as_str() {
            "--spi-timing" => {
                let Some(val) = rest.get(i + 1) else {
                    return Err("missing value for --spi-timing".into());
                };
                spi_timing = val.as_str();
                i += 2;
            }
            "--wall-timeout-ms" => {
                let Some(val) = rest.get(i + 1) else {
                    return Err("missing value for --wall-timeout-ms".into());
                };
                let parsed: u64 = val
                    .parse()
                    .map_err(|_| format!("invalid --wall-timeout-ms '{val}'"))?;
                if parsed == 0 {
                    return Err("--wall-timeout-ms must be >= 1".into());
                }
                wall_timeout_ms = Some(parsed);
                i += 2;
            }
            _ => break,
        }
    }
    if rest.len() - i != 2 {
        return Err("expected SCENARIO OUTDIR".into());
    }
    Ok((rest[i].as_str(), rest[i + 1].as_str(), spi_timing, wall_timeout_ms))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("parse-scenario") if args.len() == 3 => cmd_parse_scenario(&args[2], false),
        Some("parse-scenario") if args.len() == 4 && args[2] == "--json" => cmd_parse_scenario(&args[3], true),
        Some("decode-i2c-trace") if args.len() == 3 => cmd_decode_i2c_trace(&args[2]),
        Some("cap-control") if args.len() == 2 => cmd_cap_control(),
        Some("run") => match parse_run_args(&args[2..]) {
            Ok((scn, out, timing, wall)) => cmd_run(scn, out, timing, wall),
            Err(e) => {
                eprintln!("host-sim: {e}");
                eprintln!(
                    "usage: nanovna-host-sim run [--spi-timing timed|zero-tick] [--wall-timeout-ms MS] SCENARIO OUTDIR"
                );
                ExitCode::from(2)
            }
        },
        _ => {
            eprintln!(
                "usage: nanovna-host-sim {{parse-scenario FILE|decode-i2c-trace FILE|cap-control|run [--spi-timing timed|zero-tick] [--wall-timeout-ms MS] SCENARIO OUTDIR}}"
            );
            ExitCode::from(2)
        }
    }
}
