# Host instrument simulator (T11)

Runs the production `no_std` Rust instrument (`rust/crates/vna-app`, owned by
T13) on the host over `vna-sim` against shared plain-C bus-level device models
(`tests/sim-models/`), driven by the same `nanovna-scenario 1` scripts as the
T12a whole-application C host oracle (`tests/reference-app/`), and compares
both records with one mechanical comparator (`py/compare.py`).

## Current status (M1 groundwork)

Built and verified before `rust/crates/vna-app` lands from T13:

- `tests/sim-models/si5351_decode.{c,h}` + `test_si5351_decode.c`: plain-C11
  Skyworks/Silicon Labs AN619 register-file decoder (`0x60` I²C writes ->
  PLLA/PLLB, CLK0/CLK1/CLK2, fundamental and 3/5..11/13 harmonic NanoVNA
  `rf_hz`/`if_hz` recovery without inspecting firmware state). Tested against
  independent AN619 hand-calculated equations (`-O2` and ASan/UBSan) and
  cross-checked on all 101 sweep points (`50 kHz..900 MHz`, bands `1/1` and
  `3/5`) of the real C `S0_m1` `i2c.trace`.
- `tests/host-sim/`: standalone harness (`Cargo.toml`, `build.rs`,
  `csrc/models_shim.c`, `src/{limits,ffi,adapters,scenario,record,lib,main}.rs`)
  implementing the `vna-hal` adapters (`SimDisplaySpi`/`SimLcdResetPin` over
  `lcd_ili9341` + `vna_sim::TimedSpi`, `SimI2c` over `i2c_bus` +
  `si5351_decode`, `SimFlash` over 4-byte-aligned `flash`, `SimCdc`/`SimUart`
  over `cdc_pipe`, `SimAudioSource` over `tone_dut`, and `BoundedSystem`
  enforcing the board-bounded 1 ms `wait_for_interrupt()` rule).
  `rust/crates/vna-sim` keeps `#![forbid(unsafe_code)]`; all FFI stays in
  `tests/host-sim/` (zero climbs out of `rust/`).
- `scenarios/S0_m1.scn` + `expected/S0_m1.SHA256SUMS`: verified C-side record
  from T12a (`e9d0a08` on pinned baseline `cb6427c`), deterministic across
  `O2` twice, `O0`, and ASan/UBSan (`data 0` 101 rows, max dev `3.536e-05`).
- `py/compare.py`: mechanical three-tier comparator (full-frame exact
  `*.rgb565`, byte-exact console text/control/capture/flash/tick-stripped I²C,
  stated-rule host float and LCD trace invariants) with 5 runnable negative
  controls (`dut-magnitude-perturbed`, `console-byte-flipped`,
  `framebuffer-pixel-flipped`, `i2c-bus-perturbed`, and
  `runaway-loop-and-trace-cap`).

## Usage (host rule: 6 GiB memory cap, max 3 jobs)

```sh
systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- \
  env CARGO_BUILD_JOBS=3 tests/host-sim/run check
```

## Committed hard limits (`src/limits.rs`)

- `MAX_LOOP_STEPS = 200_000`
- `MAX_INTERRUPTS_PER_DIRECTIVE = 1_000_000`
- `DEFAULT_WAIT_LIMIT_TICKS = 6_000_000` (60 s), `MAX_WAIT_LIMIT_TICKS = 60_000_000` (600 s)
- `MAX_CONSOLE_BYTES = 16 MiB`
- `MAX_TRACE_BYTES = 32 MiB` per bus trace
- `WFI_BOUND_US = 1_000` (1 ms board-bounded `wait_for_interrupt`)

## Scope and limits

- Expected values come strictly from the C oracle (`cb6427c` via
  `rust/checks/c-baseline`) or T02 fixtures, never from the Rust under test.
- Host x86-64 IEEE-754 floats are not ARM F072 soft-float (`libgcc`); ARM
  float bit-exactness and stack/ABI checks remain with T12 (`tests/target-emu/`).
- Until T01/A10 (`80f18a9`) and T12a (`e9d0a08`) land on `master`, `run`
  extracts those pinned revisions into `~/.cache/build/nanovna-rust-port/t11/`
  automatically and switches to the working tree as soon as they land.
