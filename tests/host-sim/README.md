# Host instrument simulator (T11)

Runs the production `no_std` Rust instrument (`rust/crates/vna-app`, owned by
T13) on the host over `vna-sim` against shared plain-C bus-level device models
(`tests/sim-models/`), driven by the same `nanovna-scenario 1` scripts as the
T12a whole-application C host oracle (`tests/reference-app/`), and compares
both records with one mechanical comparator (`py/compare.py`).

## Current status (M1 + M2 host-sim runner and comparator)

Built to run against the current working tree (`--use-tree`,
`vna_app_abi=integration-dma`) and against the known working historical
pre-DMA integration pin (`HOST_SIM_HAL_PIN=b4c28ab` with pinned T12a
`658fa92d58efebf2d3ca5ee81cb79ee78e4e5fe1`, auto-selecting
`vna_app_abi=integration`). Earlier pre-typed-RTC pins (including default
`HOST_SIM_HAL_PIN=80f18a9` and historical `5cd5427`) currently fail
compilation before integration with six missing `RtcRegisters`/`RtcControl`
BCD API errors against `SimRtc` (a separate pre-existing compatibility
finding):

- `tests/sim-models/si5351_decode.{c,h}` + `test_si5351_decode.c`: plain-C11
  Skyworks/Silicon Labs AN619 register-file decoder (`0x60` I²C writes ->
  PLLA/PLLB, CLK0/CLK1/CLK2, all 7 NanoVNA harmonic pairs `1/1`, `3/5`, `5/7`,
  `7/9`, `9/11`, `11/12` [band 15, 2.7 GHz], `11/13`, exact signed rational
  `if_num`/`if_den`, and latched register readback). Tested against independent
  AN619 equations (`-O2` and ASan/UBSan) and cross-checked on all 101 sweep
  points (`50 kHz..900 MHz`, bands `1/1` and `3/5`) of the real C `S0_m1`
  `i2c.trace`.
- `tests/host-sim/`: standalone harness (`Cargo.toml`, `build.rs`,
  `csrc/models_shim.c`, `src/{limits,ffi,adapters,scenario,record,runner,lib,main}.rs`)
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
  prefixes on `events.log` and all trace files [invalid UTF-8 and non-numeric
  prefixes fail cleanly with JSON `ok: false` rather than raising a traceback
  or being stripped], zero `FAIL` / `-> FAIL` lines, validated `expect-flash`
  `-> pass` receipts [address, size, magic, erased byte length, C-vs-Rust
  equality on retained `expect-flash record` checksums, and direct agreement
  with each side's final `flash.bin` magic, stored checksum, independently
  recomputed `P-CHECKSUM`, and erased bytes for every `expect-flash` after the
  final `send`] matching the scenario's `expect-flash` directives, equal flash
  counts in `events.log`, non-empty `i2c.trace` validated against the exact
  `i2c_bus.c` codec-decode state machine on both sides (plus 7-bit address and
  `>= 1` payload byte), `lcd.trace` RAMWR/MADCTL invariants on both sides,
  exact board save-area extent `flash.bin` (`32768 B` for `F072`, `116736 B`
  for `F303`), exact board-sized `*.rgb565` frames verified bit-exact against
  their companion `*.ppm` files, strict numeric-tick-stripped `i2c.trace` with
  one narrow `COMPAT.md` Group 1 initial boot console-wait 4 ms sweep-phasing
  rule (exact `+400`-tick pre-send boot window shift in `events.log`, `1..=16`
  extra free-running sweep-register writes / `<= 4` codec input selects
  strictly in `(t_c_win, t_r_win]`, exact prefix and suffix equality around
  `t_c_win`, and byte-exact continuation of every earlier occurrence of the
  preceding sweep point inside C's free-running sweep), and
  wire-format-framed console replies — decoding firmware terminal backspace
  (`\x08 \x08\0`), high-bit (`0x80..0xff`) echo, quoted arguments, and `uint16`
  point narrowing, rejecting bare interior CR and leading `+` on scenario
  integers at intake, enforcing unasserted `data` row counts and `capture`
  board byte counts, comparing finite fixed-point numbers with exact `Decimal`
  precision above `2^53`, normalizing only the `Build Time:` line in place on
  `info` when `--allow-build-time-diff` is passed, and enforcing `expect-reply`,
  `expect-capture`, and `expect-magnitude` uniformly across all commands), full
  positive/negative-control suite (`--self-check`), and an AST reporting-site +
  regex/logic mutation audit killing 100% of reporting sites with zero
  allow-list exemptions (executed inside `tests/host-sim/run check` and
  standalone via `tests/host-sim/run mutants`).

## Usage (host rule: 6 GiB memory cap, max 3 jobs)

```sh
systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- \
  env CARGO_BUILD_JOBS=3 tests/host-sim/run --use-tree check
```

By default `run` builds strictly against pinned commits (`HOST_SIM_HAL_PIN=80f18a9`,
`HOST_SIM_T12A_PIN=658fa92d58efebf2d3ca5ee81cb79ee78e4e5fe1`) and never silently swaps in working-tree files.
Because `80f18a9` (and earlier `vna-hal` pins such as `5cd5427`) currently fail
compilation against `SimRtc`'s typed `RtcRegisters`/`RtcControl` BCD API (a
separate pre-existing compatibility finding), pass `--use-tree` (or
`HOST_SIM_USE_TREE=1`) to build against the current working tree
(`vna_app_abi=integration-dma`), or `HOST_SIM_HAL_PIN=b4c28ab` (with pinned
T12a `658fa92d58efebf2d3ca5ee81cb79ee78e4e5fe1`) for the known working
historical pre-DMA integration pin (`vna_app_abi=integration`); full 40-char
provenance is always logged and written to `$HOST_SIM_OUT/provenance.json`. Because `rust/Cargo.toml` sets `panic = "abort"`,
`run` passes `--config 'profile.dev.panic="unwind"'` so `SimAbort` and
`vna_sim::SimExit` unwind cleanly (enforced at compile time in `src/limits.rs`).
For staged archive builds (`HOST_SIM_HAL_PIN=...`), `run` exports
`NANOVNA_C_BASELINE_REPOSITORY` from the enclosing Git repository automatically
so `vna-fatfs`'s `checks/c-baseline` resolves cleanly without manual environment
setup (override `NANOVNA_C_BASELINE_REPOSITORY` if invoking staged Cargo builds
directly outside a Git checkout).

Interface selection against `crates/vna-app` is compile-checked (with zero
`build.rs` text/substring probing):

- Default when `crates/vna-app` is present (`HOST_SIM_VNA_APP_ABI` unset or
  empty `""`): `run` compile-probes the staged workspace with `cargo check`
  against `--features fallible-capture` first (`integration-dma`: bounded DMA
  helpers + fallible `Audio::capture(&mut [[u8; 2]; 192]) -> bool`, used by the
  current tree) and falls back only to `--features instrument` (pre-DMA
  `integration`: infallible `Audio::capture(&mut [[u8; 2]; 192]) -> ()`, e.g.
  `b4c28ab`) if `fallible-capture` does not type-check and `instrument` does.
  Both modes unconditionally require `vna_app::Audio::start` and
  `vna_app::Hal::start_console` (and assert at runtime that `vna_app::boot`
  invokes both hooks once before returning). The resolved ABI
  (`"integration-dma"` or `"integration"`) is recorded in
  `$HOST_SIM_OUT/provenance.json`. Unset/empty selection never falls back to
  `legacy`: a legacy pre-boot-hooks pin or any workspace missing either boot
  hook fails compilation closed (`E0407`/`E0053`).
- Explicit `HOST_SIM_VNA_APP_ABI=integration-dma` (`--features fallible-capture`)
  or `HOST_SIM_VNA_APP_ABI=integration` (`--features instrument`) skips the
  auto-probe and strictly requires that exact `vna-app` ABI, failing at compile
  time on cross-era mismatches (`E0053`/`E0425`/`E0599`) or missing boot hooks
  (`E0407`).
- Explicit `HOST_SIM_VNA_APP_ABI=legacy` builds `--features legacy-vna-app`,
  selecting the historical pre-boot-hooks `i16` capture ABI (e.g. `58405c5`,
  subject to the baseline typed-RTC adapter requirement on `vna-hal`). A
  compile-time negative trait guard fails compilation (`E0034`) if the pinned
  `vna-app` crate defines either `Audio::start` or `Hal::start_console`, so an
  existing boot hook can never silently fall back to a default no-op.
- Unknown `HOST_SIM_VNA_APP_ABI` values (including `"auto"`), or setting a
  non-empty value on a pin without `crates/vna-app`, fail immediately (when
  unset or empty on a pin without `crates/vna-app`, `provenance.json` records
  `"vna_app_abi": "none"`). `tests/host-sim/run check` exercises live
  compile-time and boot-behavior regression controls (whitespace-reformatted
  `fn start_console (`, wrong-feature builds across eras, missing hooks failing
  both integration features, live unset/empty ABI entry points on both the
  active target and pre-DMA `b4c28ab`, and the public `mutants` entry point on
  reused/cached output directories and dirty working-tree C inputs).
  `tests/host-sim/run mutants` always runs the normal Rust build and ABI
  resolution path and unconditionally regenerates and validates the C oracle
  from the actual selected inputs in a staging directory (publishing
  `c-S0_m1-O2-1` only after `O2`x2, `O0`, `san`, and `expected/S0_m1.SHA256SUMS`
  all match) before invoking `check_mutants.py`, so reused, stale, dirty, or
  previously failed output directories cannot execute an audit on a mismatched
  simulator or rejected C reference bundle.

## Meaning of a PASS

A `compare.py: PASS` (exit 0, JSON `ok: true`) applies to fresh trusted records
produced by the pinned C oracle (`tests/reference-app/run.sh`) and Rust
host-sim (`tests/host-sim/run run-rust --spi-timing zero-tick`, or
`tests/host-sim/run compare-rust`). By contrast, `tests/host-sim/run check`
(`ALL HOST-SIM CHECKS PASSED`) validates the simulator, device models, ABI
fail-closed controls, comparator self-check, and mutant audit; it does **not**
assert C-vs-Rust parity on `S0_m1`, `S1`, or `S2`.

### Per-scenario coverage (F072)

- **`S0_m1`** (`scenarios/S0_m1.scn`): initial boot and first tone sweep
  (`refl=0.5`, `trans=0.8`). Compares the `boot` and `main` frames,
  `info` / `sweep` / `data 0` console replies, and 101 acquired rows with
  `|S11|` within `1e-4` of `0.5`.
- **`S1`** (`tests/reference-app/scenarios/S1.scn` at the T12a pin): adds
  `version` and `frequencies`, an 11-point `scan 1000000 10000000 11 7` with
  `|S11|` and `|S21|` within `1e-4` of `0.5` and `0.8`, 11 `data 0` rows,
  `pause` / `sweep` / invalid `bogus` / `resume`, and an exact 153600-byte raw
  `capture` verified against its framebuffer. Compares all four declared
  snapshots (`boot`, `main`, `capture`, `after_scan`).
- **`S2`** (`tests/reference-app/scenarios/S2.scn` at the T12a pin): console
  flash lifecycle from erased flash through empty `recall 1`, saving and
  restoring a 21-point sweep in slot 1, `saveconfig`, wrong (`4321`) and right
  (`1234`) `clearconfig` keys, post-clear `recall 1`, and `save 0`. Checks all
  asserted replies, six ordered `expect-flash` range/magic/erasure receipts
  (and equal `expect-flash record` checksums across C and Rust), equal flash
  counters, bit-exact final 32768-byte `flash.bin` verified directly against
  the final slot-0 record (magic, stored checksum, independently recomputed
  `P-CHECKSUM`, and receipt checksum) and final erased range, and the `saved`
  frame. **Runner attestation limit**: the final `flash.bin` image cannot
  independently prove the contents of earlier overwritten or erased slots
  (for example, slot 1 and config before `clearconfig 1234`, before the final
  `send`); those intermediate states rely on the runners' `events.log`
  receipts.

### Per-scenario coverage (F303 / H4)

There is no whole-app C host oracle for F303 / H4. F303 coverage combines
independent contract verification on Rust host-sim bundles (`verify_f303.py`)
with handler-level comparison against compiled stock F303 C (`verify_f303_capture_c.py`):

- **`S0_h4`** (`scenarios/S0_h4.scn`, via `tests/host-sim/run verify-f303` and
  `check`): 401-point sweep (`10..12 MHz`, `dut tone refl=0.5 trans=0.8`),
  480×320 ST7796S framebuffer (`boot`, `main`, with non-zero H4-only pixels at
  `x >= 320` and `y >= 240`), 307,200-byte raw `capture`, `scan`/`data 0`/`data 1`
  against analytical tone expectations, `si5351_decode` 401-point frequency
  grid verification on `i2c.trace`, and 116,736-byte F303 flash (`save 6`,
  `saveconfig`, `P-CHECKSUM`). Verified by `py/verify_f303.py` (default
  `--mode s0-h4`) plus live F072 substitution rejection and 10 mutation controls.
- **`S0_h4_rle8`** (`scenarios/S0_h4_rle8.scn`, via `tests/host-sim/run verify-f303`
  and `check`): F303 compressed capture (`__CAPTURE_RLE8__`) across three frame
  and palette states:
  - Default frame (`default.rgb565`, default palette): raw `capture`,
    `capture 1`, and non-numeric alias `capture rle`.
  - Unmapped frame (`unmapped.rgb565`, unchanged default framebuffer after
    `pause` and three custom colliding `color` edits before redraw):
    `capture 1` only (exercising 1,571 real off-palette pixels falling back to
    index `0` and black `0x0000` mapping to first-match index `4`).
  - Custom redrawn frame (`custom.rgb565`, after `run for 500ms` redraw):
    `capture 1` only (exercising colliding index selection `6 -> 2`), followed
    by `color` dump and `saveconfig` (`Config.palette` persistence).
  Verified by `py/verify_f303.py --mode rle8`: `SHA256SUMS`, manifest, full
  scenario grammar and `board F303` validation via `nanovna-host-sim
  parse-scenario --json`, `events.log` numeric tick-prefix syntax and
  file-order command/receipt association (all scenario-declared `expect-reply`
  directives — empty `pause` and three `color`-set replies plus `saveconfig` —
  `expect-capture`, and `expect-flash` associated with `saveconfig`; file
  ordering is checked independently of tick monotonicity across lines), all 3
  frames/PPMs, 1,600 ordered `RAMRD` rows in `lcd.trace`, `console.bin` replies
  and RLE8 framing/palette/PackBits decode, `flash.bin` `Config.palette`
  reconciliation, live F072 substitution rejection, and 21 re-hashed mutation
  controls. Does **not** inspect `i2c.trace` (I2C/Si5351 checks live in `S0_h4`
  and F072 `compare.py`).
- **Compiled stock C H4 capture-handler comparison** (`py/verify_f303_capture_c.py`
  and `tests/host-sim/run verify-f303-capture-c`): Rust host-sim produces the
  snapshots (`*.rgb565`), `lcd.trace`, `console.bin`, and `flash.bin`. Compiled,
  pinned stock F303 `H4.elf` (`cb6427c9`, verified by raw load image SHA-256
  via `arm-none-eabi-objcopy`) runs in a fresh Unicorn CPU per call with
  post-init stock `.data`/`.bss` over `tests/reference-c/arm/armexec.py`,
  reading the shared Rust-rendered RGB565 framebuffer through the modeled
  SPI1/GPIO/DMA1 `RAMRD` peripheral endpoint. Its initial palette comes from
  the stock ELF; for `unmapped` and `custom`, compiled `cmd_color`
  independently replays the same three textual RGB24 edits (Rust `flash.bin`
  `Config.palette` is a comparison target, never fed as an input to regular C
  runs; only the private duplicate-order negative control overrides C's
  palette). On `default.rgb565`, compares compiled `cmd_capture(0, 0)` (raw
  `capture`), `cmd_capture(1, ["1"])` (`capture 1`), and `cmd_capture(1, ["rle"])`
  (non-numeric alias `capture rle`); on `unmapped.rgb565` and `custom.rgb565`,
  compares `cmd_color` + `cmd_capture(1, ["1"])` (`capture 1`). Checks framing,
  palette bytes/indices, row lengths, PackBits content, complete wire stream,
  ordered `RAMRD` row CRCs, and discriminating controls (raw `row-swap` and
  `pixel-byte-swap`; RLE8 `rle8-row-swap`, `rle8-pixel-byte-swap`,
  `rle8-palette-entry-change`, `rle8-palette-duplicate-order`,
  `rle8-packbits-reencode-equivalent`, 5 `rle8-framing` rejections,
  13 `rle8-bundle-validation` scenario/reply/receipt checks, and
  `rle8-alias-mismatch-retention`). Preserves any first mismatch without
  canonicalization, retaining both original C and Rust streams alongside
  structured diagnostic JSON (`rle8-mismatch-capture-rle.json` +
  `c-rle8-capture-rle.bin`/`rust-rle8-capture-rle.bin` on the alias branch;
  `rle8-mismatch-{default,unmapped,custom}.json` +
  `c-rle8-{case}.bin`/`rust-rle8-{case}.bin` on the case branches;
  `c-rle8-raw-default.bin`/`rust-rle8-raw-default.bin` on raw mismatch inside
  `S0_h4_rle8`). **Model scope limits**: covers the compiled C capture and
  `cmd_color` handlers and emitted bytes at an accepting `shell_write` sink
  with immediate modeled SPI1/DMA1 completion; leaves stock C redraw, boot
  execution, whole-app/I2C execution, shell line parsing, USB CDC
  packetization, physical ST7796S panel timing, ChibiOS interrupts/concurrency,
  and Rust ARM target ABI outside this result.

### Common F072 whole-app coverage (`compare.py`) and non-claims

- **Checked across all F072 whole-app comparisons (`compare.py`: `S0_m1`, `S1`,
  `S2`)**: scenario SHA-256 digest and integer
  `exit_status == 0`; per-bundle `SHA256SUMS` self-integrity and equal file
  sets; Rust `manifest.json` `schema` and `spi_timing`; wire-framed
  `console.bin` at the configured `--data-tol` and documented in-place
  `Build Time:` exception (`--allow-build-time-diff`); bit-exact board-sized
  `*.rgb565` snapshots and matching `*.ppm` images; exact board-extent
  `flash.bin` (`32768 B` for `F072`, `116736 B` for `F303`) verified against
  every trailing `expect-flash` directive after the final `send`; equal ordered
  `i2c.trace` payload text with numeric ticks stripped, replayed against the
  exact `tests/sim-models/i2c_bus.c:58-75` codec-decode state machine from
  initial `codec_page = 0` (`addr == 0x18` and `n >= 2` required for
  annotations, at most one `| page=<u8>` per transfer at `reg == 0`, exact
  `| p1r37=<XX> input=<-1|0|1>` when `codec_page == 1` and `reg == 0x37`), plus
  two comparator-level NanoVNA transfer bounds not enforced by `i2c_bus.c`
  itself (7-bit address `00..7F` and `>= 1` payload byte), plus the narrow
  `COMPAT.md` Group 1 initial boot console-wait 4 ms sweep-phasing rule when
  `events.log` shows the exact `+400`-tick pre-send boot window shift and the
  extra `1..=16` sweep-register writes (`<= 4` codec input selects) strictly in
  `(t_c_win, t_r_win]` continue every prior free-running C sweep cycle
  byte-for-byte with exact prefix and suffix equality; per-side `lcd.trace`
  RAMWR (`2C`) and MADCTL (`36 == 28`) invariants; and clean JSON `ok: false`
  errors on invalid UTF-8 in text traces/logs.
- **Not proved by a PASS**:
  - **No F303 whole-app or F303 I2C C-vs-Rust parity**: whole-app C-vs-Rust
    comparison and `i2c.trace` equality apply only to the F072 `compare.py`
    scenarios (`S0_m1`, `S1`, `S2`). F303 `S0_h4` checks Rust `i2c.trace`
    against `si5351_decode` only; F303 `S0_h4_rle8` does not check `i2c.trace`;
    and `verify_f303_capture_c.py` compares only the compiled stock C capture
    and `cmd_color` handlers on the shared Rust-rendered framebuffer.
  - **No LCD stream equality**: raw `lcd.trace` command streams differ across C
    and Rust (only per-side RAMWR/MADCTL invariants and snapshot pixels are
    checked).
  - **No boot or bus timing equality**: virtual timestamps are stripped from
    `i2c.trace`/`flash.trace` and `events.log` ticks are not compared globally
    (only the narrow Group 1 pre-send `+400`-tick boot window checks timestamps
    when accepting the extra free-running sweep points in `(t_c_win, t_r_win]`).
  - **No untaken-command or untaken-board equivalence**: only exercised
    directives on the scenario's board are checked (`compare.py` compares F072
    against T12a C host oracle; F303 / H4 uses `verify_f303.py` and compiled
    stock C `verify_f303_capture_c.py`).
  - **No ARM or physical-device behavior**: host x86-64 runs do not prove ARM
    codegen/ABI/soft-float/FPU (T12 Unicorn) or retained hardware/ISR behavior
    (T16 hardware).
  - **No producer authenticity from hashes/schema alone**: on externally
    imported records, `SHA256SUMS`, manifest schema, and trace/extent grammar
    reject malformed or mismatched bundles, but cannot by themselves prove
    which binary generated two identically-crafted records or verify
    intermediate overwritten flash states beyond runner attestation.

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
  `expect-flash` `-> pass` receipts validating address, size, magic, erased
  byte length, and C-vs-Rust equality of retained `expect-flash record`
  checksums for every scenario `expect-flash` directive, and matching
  bus-level flash counts `flash_erases`, `flash_programs`, `flash_errors`; raw
  event lines and C two-thread scheduler counters differ and are not compared
  byte-for-byte; any `expect-flash` directive after the final `send` is
  verified directly against each side's final `flash.bin` image (magic, stored
  checksum, independently recomputed `P-CHECKSUM`, receipt checksum, and erased
  bytes), while earlier pre-final overwritten or erased flash states rely on
  the runners' validated `events.log` receipts [runner attestation]), and
  `lcd.trace` invariants on both C and Rust (numeric tick prefixes, non-zero
  RAMWR `2C`, valid `MADCTL == 0x28`; raw LCD traces differ across C and Rust).
  Console segmentation frames binary `capture` and `scan`/`scan_bin` replies by
  wire length before searching for `ch> ` (with firmware quote stripping,
  `uint16` point narrowing, and terminal backspace / high-bit echo decoding),
  enforces unasserted `data` row counts and `capture` board byte counts, and
  enforces scenario-declared prompt/command completion boundaries (so boot-only
  no-prompt runs and unwaited tail commands pass while empty or short consoles
  fail). Cross-language byte-exact checks apply to scenario-matched board-sized
  `*.rgb565` frames (plus bit-exact companion `*.ppm` verification), exact
  board-extent `flash.bin` (`32768 B` for `F072`, `116736 B` for `F303`;
  required whenever `flash_erases > 0`, `flash_programs > 0`, or the scenario
  has final `expect-flash` directives), and non-float console replies; strict
  non-empty numeric-tick-stripped exact checks apply to `i2c.trace` (replaying
  the exact `i2c_bus.c:58-75` codec-decode state machine on both sides, plus
  7-bit address `00..7F` and `>= 1` payload byte, which `i2c_bus.c` itself does
  not restrict, and allowing only the `COMPAT.md` Group 1 pre-send `+400`-tick
  boot sweep-phasing continuation inside `(t_c_win, t_r_win]`) and `flash.trace`
  (invalid UTF-8 and non-numeric tick prefixes fail cleanly with JSON
  `ok: false`).
  Agreed Option B with T12a: `tests/sim-models/flash.c` counts programmed
  halfwords (`f->programs += done`, matching RM0091 16-bit flash writes
  regardless of call chunking) so `flash_programs` stays in `FLASH_KEYS`.
  Starting at `e46b490`/`658fa92`, both harnesses emit 32 KiB `flash.bin`
  (`0x08018000..0x08020000` on F072) in every run.
- **DUT audio feed (F4)**: T11 drives `tone_dut` from `si5351_decode` at the
  physical 26 MHz crystal, emitting exact silence (all zeros) when outputs are
  disabled/unlocked, `IF == 0`, `|IF| < 1 Hz`, or `|IF| >= fs/2`, and
  preserving negative-IF phase conjugation (`LO < RF`). The landed T12a oracle
  (`9a54b7e`) still feeds `si5351_get_frequency()` and `config._IF_freq`
  (`glue/app.c:268`) and will switch to `si5351_decode` + `tone_dut_fill_exact`
  in its follow-up (`i2c.trace` equality already catches synthesizer register
  differences meanwhile).
- **M2 runner guard**: a loop that only reads `Monotonic::now()` advances no
  virtual time; the M2 runner (`src/runner.rs`) enforces an outer wall-clock
  timeout (`DEFAULT_WALL_TIMEOUT_MS`, configurable via `--wall-timeout-ms`,
  exit code 3) in addition to the virtual-time and interrupt caps.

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
