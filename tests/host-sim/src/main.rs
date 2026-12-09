//! CLI driver for nanovna-host-sim (T11).
//! Subcommands:
//!   parse-scenario <FILE>        Validate a `nanovna-scenario 1` file (exit 0 or 2).
//!   decode-i2c-trace <FILE>      Replay 0x60 writes from an i2c.trace through si5351_decode.
//!   cap-control                  Runaway-loop & trace-cap guard negative control (exits 3).
//!   run <SCENARIO> <OUTDIR>      Execute production `vna-app::Instrument` (awaits vna-app pin).

use std::env;
use std::fs;
use std::process::ExitCode;

use nanovna_host_sim::ffi::{I2cBusModel, Si5351Decode};
use nanovna_host_sim::limits::SimLimits;
use nanovna_host_sim::run_bounded_loop;
use nanovna_host_sim::scenario::parse_scenario;

fn cmd_parse_scenario(path: &str) -> ExitCode {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("host-sim: read {path}: {e}");
            return ExitCode::from(2);
        }
    };
    match parse_scenario(&text) {
        Ok(sc) => {
            println!(
                "scenario={} board={:?} refl={} trans={} directives={}",
                sc.name, sc.board, sc.dut.refl, sc.dut.trans, sc.directives.len()
            );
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
        max_trace_bytes: 128,
        ..SimLimits::default()
    };
    let loop_err = run_bounded_loop(tight, |_| false);
    let mut i2c = I2cBusModel::new(tight.max_trace_bytes);
    let mut trace_err = Ok(());
    for tick in 0..50 {
        if let Err(e) = i2c.write(tick, 0x18, &[0x00, 0x01]) {
            trace_err = Err(e);
            break;
        }
    }
    match (loop_err, trace_err) {
        (Err(e1), Err(e2)) => {
            eprintln!("host-sim cap-control triggered as required: {e1}; {e2}");
            ExitCode::from(3)
        }
        _ => {
            eprintln!("host-sim cap-control FAILED: limit was not enforced");
            ExitCode::SUCCESS
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("parse-scenario") if args.len() == 3 => cmd_parse_scenario(&args[2]),
        Some("decode-i2c-trace") if args.len() == 3 => cmd_decode_i2c_trace(&args[2]),
        Some("cap-control") if args.len() == 2 => cmd_cap_control(),
        Some("run") if args.len() == 4 => {
            if cmd_parse_scenario(&args[2]) != ExitCode::SUCCESS {
                return ExitCode::from(2);
            }
            eprintln!(
                "host-sim: scenario {} valid; production Instrument runner awaits rust/crates/vna-app pin from T13",
                args[2]
            );
            ExitCode::from(4)
        }
        _ => {
            eprintln!(
                "usage: nanovna-host-sim {{parse-scenario FILE|decode-i2c-trace FILE|cap-control|run SCENARIO OUTDIR}}"
            );
            ExitCode::from(2)
        }
    }
}
