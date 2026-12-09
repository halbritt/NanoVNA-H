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
  PLLA/PLLB, CLK0/CLK1/CLK2, all 7 NanoVNA harmonic pairs `1/1`, `3/5`, `5/7`,
  `7/9`, `9/11`, `11/12` [band 15, 2.7 GHz], `11/13`, exact signed rational
  `if_num`/`if_den`, and latched register readback). Tested against independent
  AN619 equations (`-O2` and ASan/UBSan) and cross-checked on all 101 sweep
  points (`50 kHz..900 MHz`, bands `1/1` and `3/5`) of the real C `S0_m1`
  `i2c.trace`.
- `tests/host-sim/`: standalone harness (`Cargo.toml`, `build.rs`,
  `csrc/models_shim.c`, `src/{limits,ffi,adapters,scenario,record,lib,main}.rs`)
  implementing the `vna-hal` adapters (`SimDisplaySpi`/`SimLcdResetPin` over
  `lcd_ili9341` + `vna_sim::TimedSpi`, `SimI2c` over `i2c_bus` +
  `si5351_decode`, `SimFlash` over 4-byte-aligned `flash` matching the board's
  exact atomic pre-check/rewrite rules, `SimCdc`/`SimUart` over `cdc_pipe` with
  scriptable prefix chunking, `SimAudioSource` over `tone_dut`, and
  `BoundedSystem` + `SimClock` sharing one `SimScheduler` so audio DMA
  interrupts dispatch at exact virtual timestamps during both `wait_for_interrupt`
  and `delay`). `rust/crates/vna-sim` keeps `#![forbid(unsafe_code)]`; all FFI
  stays in `tests/host-sim/` with `// SAFETY:` comments and dynamic frame sizing.
- `scenarios/S0_m1.scn` + `expected/S0_m1.SHA256SUMS`: verified C-side record
  from T12a (`658fa92` on pinned baseline `cb6427c`), deterministic across
  `O2` twice, `O0`, and ASan/UBSan (`data 0` 101 rows, max dev `3.536e-05`,
  32 KiB erased `flash.bin`).
- `py/compare.py` + `py/check_mutants.py`: mechanical comparator requiring
  `--scenario` (tokenized and validated with the exact `nanovna-scenario 1`
  runner grammar, parity-checked against `nanovna-host-sim parse-scenario --json`,
  and failing if missing, malformed, or SHA-256-mismatched with either
  manifest), independent `SHA256SUMS` self-integrity and file-name-set checks
  (raw `SHA256SUMS`, `manifest.json`, `events.log`, and `lcd.trace` differ
  across C and Rust; the comparator checks per-bundle integrity, manifest
  integer `exit_status == 0` [rejecting booleans] / scenario SHA-256 /
  `schema == "nanovna-host-sim/1"` and `spi_timing` intake on the Rust side
  [the surrogate C-vs-C exception requires BOTH explicit `--allow-c-candidate`
  AND the recognized `nanovna-reference-app-manifest 1` shape], numeric tick
  prefixes on `events.log` and all trace files [non-numeric prefixes fail
  rather than being stripped], zero `FAIL` / `-> FAIL` lines, validated
  `expect-flash` `-> pass` receipts [address, size, magic, erased byte length]
  matching the scenario's `expect-flash` directives, equal flash counts in
  `events.log`, non-empty `i2c.trace` and `lcd.trace` RAMWR/MADCTL invariants
  on both sides, non-empty `flash.bin`, exact board-sized `*.rgb565` frames
  verified bit-exact against their companion `*.ppm` files, strict
  numeric-tick-stripped `i2c.trace`, and wire-format-framed console replies —
  decoding firmware terminal backspace (`\x08 \x08\0`), high-bit (`0x80..0xff`)
  echo, quoted arguments, and `uint16` point narrowing, rejecting bare interior
  CR and leading `+` on scenario integers at intake, enforcing unasserted
  `data` row counts and `capture` board byte counts, comparing finite
  fixed-point numbers with exact `Decimal` precision above `2^53`, normalizing
  only the `Build Time:` line in place on `info` when `--allow-build-time-diff`
  is passed, and enforcing `expect-reply`, `expect-capture`, and
  `expect-magnitude` uniformly across all commands), full positive/negative-control
  suite (`--self-check`), and an AST reporting-site + regex/logic mutation audit
  killing 100% of reporting sites with zero allow-list exemptions (executed
  inside `tests/host-sim/run check` and standalone via `tests/host-sim/run mutants`).

## Usage (host rule: 6 GiB memory cap, max 3 jobs)

```sh
systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- \
  env CARGO_BUILD_JOBS=3 tests/host-sim/run check
```

By default `run` builds strictly against pinned commits (`HOST_SIM_HAL_PIN=80f18a9`,
`HOST_SIM_T12A_PIN=658fa92d58efebf2d3ca5ee81cb79ee78e4e5fe1`) and never silently swaps in working-tree files.
Pass `--use-tree` (or `HOST_SIM_USE_TREE=1`) to explicitly build against the
working tree; full 40-char provenance is always logged and written to
`$HOST_SIM_OUT/provenance.json`. Because `rust/Cargo.toml` sets `panic = "abort"`,
`run` passes `--config 'profile.dev.panic="unwind"'` so `SimAbort` and
`vna_sim::SimExit` unwind cleanly (enforced at compile time in `src/limits.rs`).
For staged archive builds (`HOST_SIM_HAL_PIN=...`), `run` exports
`NANOVNA_C_BASELINE_REPOSITORY` from the enclosing Git repository automatically
so `vna-fatfs`'s `checks/c-baseline` resolves cleanly without manual environment
setup (override `NANOVNA_C_BASELINE_REPOSITORY` if invoking staged Cargo builds
directly outside a Git checkout). `build.rs` probes `vna-app/src/lib.rs` so
`SimAudio::capture`, `Audio::start`, and `Hal::start_console` adapt cleanly to
both the integration signature (`&mut [[u8; 2]; 192]`, pin `5cd5427`) and
earlier pins (`&mut [i16; 192]`, pin `58405c5`).

## Committed hard limits (`src/limits.rs`)

Every limit immediately terminates the simulated run via typed `SimAbort` panic
(caught at the runner boundary and reported with exit code 3), never returning
with frozen time or converting trace caps into bus faults:

- `MAX_LOOP_STEPS = 200_000`
- `MAX_INTERRUPTS_PER_DIRECTIVE = 3_000_000` (covers the full 600 s ceiling at 4 kHz audio)
- `DEFAULT_WAIT_LIMIT_TICKS = 6_000_000` (60 s), `MAX_WAIT_LIMIT_TICKS = 60_000_000` (600 s), enforced on `wait_for_interrupt()`, `idle()`, and `delay()`
- `MAX_CONSOLE_BYTES = 16 MiB`
- `MAX_TRACE_BYTES = 32 MiB` per bus trace (`i2c.trace`, `lcd.trace`)
- `WFI_BOUND_US = 1_000` (1 ms board-bounded `wait_for_interrupt`)

## Agreed T11/T12a interface contract

- **Record & flash comparison (F1, R33b C, R53/b/c)**: `compare.py` checks
  independent bundle self-integrity (`SHA256SUMS`: no malformed lines, missing
  targets, tampered files, or unhashed files) and matching file-name sets,
  `manifest.json` (integer `exit_status == 0`, scenario SHA-256, and
  `schema == "nanovna-host-sim/1"` + `spi_timing == expected_spi_timing`
  [default `zero-tick`] on the Rust candidate; C-vs-C surrogate comparisons
  must pass `--allow-c-candidate` explicitly and still match the recognized C
  reference-app manifest shape `format == "nanovna-reference-app-manifest 1"`
  with dict `scenario.sha256` and no Rust markers), `events.log` (numeric tick
  prefix on every line, zero `FAIL` / `-> FAIL` lines, matching ordered
  `expect-flash` `-> pass` receipts validating address, size, magic, and erased
  byte length for every scenario `expect-flash` directive, and matching
  bus-level flash counts `flash_erases`, `flash_programs`, `flash_errors`; raw
  event lines and C two-thread scheduler counters differ and are not compared
  byte-for-byte, and intermediate pre-final flash states rely on the runners'
  validated `events.log` receipts while final `flash.bin` is checked
  byte-exact), and `lcd.trace` invariants on both C and Rust (numeric tick
  prefixes, non-zero RAMWR `2C`, valid `MADCTL == 0x28`; raw LCD traces differ
  across C and Rust). Console segmentation frames binary `capture` and
  `scan`/`scan_bin` replies by wire length before searching for `ch> ` (with
  firmware quote stripping, `uint16` point narrowing, and terminal backspace /
  high-bit echo decoding), enforces unasserted `data` row counts and `capture`
  board byte counts, and enforces scenario-declared prompt/command completion
  boundaries (so boot-only no-prompt runs and unwaited tail commands pass while
  empty or short consoles fail). Cross-language byte-exact checks apply to
  scenario-matched board-sized `*.rgb565` frames (plus bit-exact companion
  `*.ppm` verification), non-empty `flash.bin` (required whenever
  `flash_erases > 0` or `flash_programs > 0`), and non-float console replies;
  strict non-empty numeric-tick-stripped exact checks apply to `i2c.trace` and
  `flash.trace` (non-numeric tick prefixes fail). Agreed Option B with T12a:
  `tests/sim-models/flash.c` counts programmed halfwords (`f->programs += done`,
  matching RM0091 16-bit flash writes regardless of call chunking) so
  `flash_programs` stays in `FLASH_KEYS`. Starting at `e46b490`/`658fa92`, both
  harnesses emit 32 KiB `flash.bin` (`0x08018000..0x08020000` on F072) in every
  run.
- **DUT audio feed (F4)**: T11 drives `tone_dut` from `si5351_decode` at the
  physical 26 MHz crystal, emitting exact silence (all zeros) when outputs are
  disabled/unlocked, `IF == 0`, `|IF| < 1 Hz`, or `|IF| >= fs/2`, and
  preserving negative-IF phase conjugation (`LO < RF`). The landed T12a oracle
  (`9a54b7e`) still feeds `si5351_get_frequency()` and `config._IF_freq`
  (`glue/app.c:268`) and will switch to `si5351_decode` + `tone_dut_fill_exact`
  in its follow-up (`i2c.trace` equality already catches synthesizer register
  differences meanwhile).
- **M2 runner guard**: a loop that only reads `Monotonic::now()` advances no
  virtual time; the M2 runner that binds `vna-app` will enforce an outer
  wall-clock timeout in addition to the virtual-time and interrupt caps.

## Hardware vs. model acceptance limits

| Area | Modelled in slice-1 host-sim | Unmodelled (deferred to T12 / later slices / T16 hardware) |
| --- | --- | --- |
| Float & ARM ABI | Host x86-64 IEEE-754 floats (`data`/`scan` normwise `1e-5` vs C host oracle; exact syntax/precision) | ARM F072 soft-float (`libgcc`), F303 FPU, stack/ABI (owned by T12 Unicorn) |
| SPI & LCD (`lcd_ili9341`) | Reset, `CASET`/`RASET`/`RAMWR`/`RAMRD`, `MADCTL == 0x28`, wire timing via `TimedSpi`, exact `*.rgb565` | SPI CPOL/CPHA/BRR control bits, LCD sleep/COLMOD/non-`0x28` MADCTL rotations, `RDDID` silicon ID |
| I²C (`i2c_bus`, `si5351_decode`) | Address allow-list (`0x18`, `0x60`; NACK unknown), codec `P1R37` IN3R/IN1R mux, full Si5351 AN619 decode + reg readback | Codec (`0x18`) register readback (returns `0`), IN2/summed MICPGA routing, electrical bus timing/clock stretching |
| Flash (`flash.c`, `SimFlash`) | Exact board rules: atomic pre-check, identical rewrite `Ok`, `0x0000`-over-data `NotErased`, `OutOfBounds`/`Unaligned` | Code-region execution faults, bus wait states, brown-out/power-loss interruption |
| CDC / UART (`cdc_pipe.c`) | Stall timeout, generation bump + RX drop on reconfig/reset, scriptable `max_write_chunk` prefix writes, hard byte cap | USB SOF framing/endpoint descriptors, UART baud-rate wire timing and framing/overrun errors |
| Audio & timing | 192 kHz / 48-frame (250 µs) DMA blocks dispatched at exact virtual timestamps during `wait_for_interrupt`, `idle`, and `delay` | Nested ISR preemption, DMA half-transfer race windows, analog mixer noise/saturation (T16 hardware) |
| Inputs / Touch / SD / RTC | Idle stubs (`SimInputs`, `SimAdc`, `SimDac`, `SimRtc`) for slice 1 | Touch/button/lever events (`inputs.c`), SD card/FatFs, RTC drift (slice 2+ / T16) |
