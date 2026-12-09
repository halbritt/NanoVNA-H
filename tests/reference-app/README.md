# Whole-application C host oracle (T12a)

**Status: slice 1 accepted and landed (master `9a54b7e`); slice 2 in work.** Slice 2 adds
scenarios one at a time (sections below): S2, the flash through the console, reviewed (R26d,
R26e) and landed at master `658fa92`; S3, calibration through the console, reviewed (R49) and
landed at master `4af2e8c`; S4, stimulus and settings, with the tone DUT fed from the Si5351
registers (`si5351_decode`, which changes no output of S1 to S3), not reviewed yet.
Slice 1: The layout and formats below follow the M0 proposal with the
changes agent-3609 (acceptance owner) required in the M0 answer. Review R26b (agent-3613)
approved `1b7af09`, and agent-3609 accepted it at `1b7af09`, reproduced in a separate build
directory; `expected/S1.SHA256SUMS` holds the accepted outputs of S1. The commits were rebased
onto master with their patches unchanged (`git range-diff`), with the one change the
acceptance asked for: ChibiOS from `rust/checks/c-baseline chibios`.

This directory builds the C firmware of the baseline
`cb6427c9c20002ebe26efd55808e50daee837bce` (F072 configuration) into one host program,
`refapp`. The firmware talks to small bus-level device models. A line-based scenario drives the
console. Each run writes a console transcript, framebuffers, an I2C trace, an LCD bus trace, an
event log, the firmware's flash save area and a manifest. The outputs are integration references for T06, T07, T08 and T10.
Slice 1 follows the V6 memo (agent-3609, VERIFICATION.md section 7) and nothing more.

## Commands

Run under the host rule (memory limit, at most 3 compile jobs; `run.sh` starts at most 3):

```
systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- tests/reference-app/run.sh check
tests/reference-app/run.sh build
tests/reference-app/run.sh run O2 tests/reference-app/scenarios/S1.scn OUTDIR
tests/reference-app/run.sh arm
```

| Command | What it does |
|---|---|
| `build` | Source farm from the pinned copy plus `patches/series`; macro rule, `bridge.h` rule, ABI probe, `CHPRINTF_USE_FLOAT`; builds `O0`, `O2` and `san`; dependency rule on every object; negative controls of the source rule |
| `run VARIANT SCENARIO OUTDIR` | One scenario with one build; writes the outputs, `SHA256SUMS` and `manifest.json`; `OUTDIR.stderr` beside it |
| `check` | `build`; the run scope check; the shared models' tests (`tests/sim-models/check.sh`, with the sanitizers); each scenario in `scenarios/` (S1, S2, S3, S4) at O2 twice, at O0 and at san; compares all outputs and both O2 manifests; UBSan triage; compares with `expected/NAME.SHA256SUMS`; 45 scenario controls; the limit controls; the 8 firmware controls; `arm`; prints the bench cross-check as BLOCKED. Exit 0 only if all pass |
| `arm` | The ARM object comparison of each patch entry |

Build output: `~/.cache/build/nanovna-rust-port/reference-app/<worktree>/` (`REFAPP_BUILD`
names another; `/tmp` and `/var/tmp` are refused). Nothing is written to the repository or to
`rust/fixtures`. `check` takes about 150 s on proximal.

## Layout

| Path | Content |
|---|---|
| `run.sh` | The only entry point |
| `tools/checks.py` | The mechanical checks `run.sh` calls (standard library only, `python3 -I -B`) |
| `patches/series`, `patches/NNNN-*.patch` | The patch list: one unified diff per defect with a header |
| `patches/ubsan-triaged.txt` | UBSan reports accepted without a patch (location and check) |
| `shim/ch.h`, `shim/hal.h`, `shim/chprintf.h` | What the firmware sees in place of ChibiOS, the HAL and CMSIS |
| `shim/override/spi.h`, `shim/override/hardware.h`, `names.txt` | Include the firmware headers unchanged, then redefine only the bus and HAL names listed in `names.txt` |
| `glue/app.c` | Firmware flags. `#define main firmware_main`, `#include "main.c"`; the kernel hooks, the HAL drivers, the peripheral objects and the functions of `hardware.c` and `usbcfg.c` |
| `glue/bridge.h` | The only interface between firmware-flag code and host-flag code |
| `glue/os.c`, `glue/os.h` | The two-thread hand-off and virtual time (host flags) |
| `glue/runner.c` | Scenario reader, bus wiring, checks and outputs (host flags) |
| `glue/abi_probe.c` | The ABI probe |
| `../sim-models/` | The device models, shared with T11: `lcd_ili9341`, `i2c_bus`, `tone_dut`, `flash`, `cdc_pipe`, each with its own test against datasheet facts (`tests/sim-models/README.md`); and T11's `si5351_decode` (AN619), which feeds the tone DUT (below) |
| `scenarios/S1.scn` to `scenarios/S4.scn` | The scenarios; `check` runs every `scenarios/*.scn` |
| `expected/NAME.SHA256SUMS` | The expected outputs of each scenario; a change is reviewed like a fixture change |
| `controls/*.patch` | Seeded firmware changes for the negative controls. Each names the outputs it must change (`# must-change:`); optional `# scenario: NAME` (default S1) and `# must-exit: N` |

## Baseline rule

Firmware C comes only from the directory `rust/checks/c-baseline` prints: the verified,
read-only `git archive` of cb6427c. `run.sh` never reads firmware C from the working tree.

1. `farm/` has real directories and one link per file into the pinned copy, so a source's own
   relative includes (`fonts/*.c`: `"../nanovna.h"`) stay in the farm. `base` beside it links
   to the pinned copy.
2. A file a patch changes becomes a copy; `git apply` applies `patches/series` in order, and
   `checks.py patch-offsets` requires every hunk at its stated line (no offset, no fuzz). The
   sha256 of each patched copy is recorded.
3. `spi.h` and `hardware.h` in the farm link to `shim/override/`, which include the originals
   as `../base/<name>`.
4. Every compile writes `-MD`. The dependency rule resolves each file read:
   - a firmware source may read the pinned copy (not a file that has a patched copy), the
     patched copies (sha256 checked again), `shim/` and `/usr` headers;
   - `glue/app.c` may also read itself and `glue/bridge.h`;
   - `os.c`, `runner.c` and the models may read only `glue/`, `tests/sim-models/` and `/usr`
     headers.
5. Negative controls in every `build`: a changed copy of `lcd.c` in the farm, and an edited
   patched `plot.c`, must both be refused.

The firmware translation units are those of the device build (`Makefile` CSRC, F072):
`main.c` (inside `glue/app.c`), `common.c si5351.c tlv320aic3204.c dsp.c plot.c ui.c lcd.c
data_storage.c vna_math.c`, `FatFs/ff.c FatFs/ffunicode.c`, the fonts, and the top-level
`chprintf.c` and `numfont16x22.c` (make finds these in the top directory before VPATH; the
device dependency files show `chprintf.c` and `numfont16x22.c`). Not compiled, replaced:
`hardware.c` and `usbcfg.c` (by `glue/app.c`, function by function) and ChibiOS (by `shim/` and
`glue/`).

## Patch list

Each patch file starts with a header (`git apply` skips it): entry, location, baseline, defect,
change, `ARM-object: unchanged` or `ARM-object: changes`, the ARM evidence or argument, and the
COMPAT report. The manifest records each patch's sha256.

The list is shared with the T08b plot oracle (agent-3618), agreed on 2026-12-08: 0001, 0003 and
0004 are the same text in both host-C builds; T08b does not need 0002 and accepts it.

| Entry | Location | Defect | ARM |
|---|---|---|---|
| 0001 | `plot.c:275` | `y*((w+7)>>3)` with negative `y` is a `uint32_t`; the pointer subtraction relies on 32-bit wraparound and moves `bmp` about 4 GiB on x86-64 (spike: ASan SEGV at `plot.c:278`) | unchanged (`run.sh arm`) |
| 0002 | `common.c:227-241` | `_delay_8t` is a Thumb asm loop. GCC deletes the non-volatile asm at -O2 (dead output) but keeps it at -O0, where x86-64 cannot assemble it | unchanged (`run.sh arm`); in H.elf `_delay_8t` at 0x08008d74 is `bx lr` |
| 0003 | `plot.c:219` | A zero span makes `grid_width` 0 and the grid computes `x % 0`: x86-64 traps (T08b) | changes; by meaning: H.elf's `__aeabi_uidivmod` (0x08000310) returns the numerator as the remainder for a zero divisor, as the patch does |
| 0004 | `plot.c:497` | Not a C defect: written in the order the fast-math device build computes (T08b: H.elf 0x08009c98), so the host's group delay rounds as the device's does | unchanged (`run.sh arm`) |

`run.sh arm` compiles each changed file with the device's own command (`make -n TARGET=F072
USE_VERBOSE_COMPILE=yes`, pinned `arm-none-eabi-gcc` 8-2018-q4, ChibiOS from
`rust/checks/c-baseline chibios`) with and without the patch, alone. For `ARM-object: unchanged`
it requires the same `objdump -dr` and byte-identical objects after `--strip-debug`. For
`ARM-object: changes` it requires that the objects differ, so the header cannot go stale, and
that the header gives its argument by meaning. Result: 0001, 0002 and 0004 unchanged, 0003
changed as declared. S1 reaches neither 0003 nor 0004; its outputs did not change when they
were added.

ChibiOS: `run.sh arm` takes the directory `rust/checks/c-baseline chibios` prints. The helper
unpacks `ChibiOS.7z` of the pinned copy once, with the Python standard library, and on every
call checks the files against the listing that `c-baseline.pin` names.

**UBSan triage, not patched.** `plot.c:298:32` (`bmp[0]<<24` with `bmp[0]` ≥ 128) and
`plot.c:305:24`, `306:24` (`1<<31`) overflow `int` in a left shift. libubsan names the check
`invalid-shift-base`. GCC documents signed `<<` as giving the two's-complement bit pattern
("Integers implementation"), for GCC 8 (ARM) and GCC 15 (host) alike, and each result is then
used as `uint32_t`, so both targets compute the same bits. The `san` build fails on any other
report, `invalid-shift-exponent` included (agent-3609: `plot.c:292`). S1 reaches all three
triaged locations.

## Macro rule

- In `glue/app.c` the only line before `#include "main.c"` is `#define main firmware_main`.
- `shim/*.h` define no name that the firmware defines (`checks.py macros` collects every
  `#define` in the firmware outside `tests/`, `ChibiOS/`, `rust/`, `docs/`: 1851 names).
- `shim/override/*.h` `#undef` and `#define` only the 16 names in `names.txt` (SPI status and
  data-register macros of `spi.h`; `palSetPad`, `palClearPad` and four `dmaChannel*` macros of
  `hardware.h`), each after an `#undef` of the original.
- Any other macro that changes a firmware-defined name needs a patch entry with a full header.

## ABI boundary

`os.c`, `runner.c` and the models reach firmware-flag code only through `glue/bridge.h`.
`checks.py bridge` allows there only fixed-width integers, `size_t`, `void` and pointers: no
`enum`, `struct`, `union`, plain `char`, `short`, `int`, `long`, floating types or bitfields.
`glue/abi_probe.c` is compiled with both flag sets: the 12 types that cross must have the same
size and alignment, and the probe must see `enum` size 1 against 4 and `char` unsigned against
signed, or it proves nothing.

## Compiler flags and defines

| Code | Flags |
|---|---|
| Firmware and `glue/app.c` | `-std=c11 -funsigned-char -fshort-enums -fsingle-precision-constant -ffp-contract=off -fno-strict-aliasing -fno-common -fno-stack-protector -fcf-protection=none -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0`, plus `-O0`, `-O2`, or (san) `-O1 -g -fno-omit-frame-pointer -fsanitize=address,undefined` |
| `os.c`, `runner.c`, models | `-std=c11 -O2 -ffp-contract=off -fno-strict-aliasing -fno-stack-protector -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0 -Wall -Wextra -Werror` (san adds the sanitizer flags) |

- `arm-none-eabi-gcc` for `cortex-m0` has unsigned `char` and one-byte enums: hence
  `-funsigned-char -fshort-enums`. `-fsingle-precision-constant` is part of the program's
  meaning on ARM.
- Float: no `-ffast-math` (the device uses it; its effect depends on optimization decisions, so
  O0 and O2 could disagree), `-ffp-contract=off`, x86-64 SSE2 with `FLT_EVAL_METHOD` 0.
- `-fwrapv` is not used: GCC does not instrument `shift-base` under it, which hid the triaged
  reports. Without it, signed overflow is undefined as on the device, and the san build reports
  it. The T08b oracle builds with `-fwrapv`; the two builds give the same results as long as no
  signed overflow happens, which the san run checks for S1.
- Defines kept (the F072 UDEFS of the `Makefile`): `-DARM_MATH_CM0`,
  `-DVERSION="1.2.50-37-gcb6427c"` (as the baseline images), `-DVNA_AUTO_SELECT_RTC_SOURCE`.
  Dropped: the port defines `CORTEX_USE_FPU`, `THUMB`, `THUMB_PRESENT`, `THUMB_NO_INTERWORKING`
  (ChibiOS port level; no firmware source tests them). From `chconf.h`, not the command line:
  `CHPRINTF_USE_FLOAT TRUE` (line 527); `build` checks it with `gcc -dM -E chprintf.c`.
- The `version` command prints `1.2.50`, not the `VERSION` define: `main.c:156-157` does
  `#undef VERSION` and `#define VERSION "1.2.50"`.
- `SOURCE_DATE_EPOCH=1796754994` for every compile, so `__DATE__` and `__TIME__` (the `info`
  command) are those of the baseline image ("Dec  8 2026", "18:36:34"). S1 does not run `info`.

## Two threads and virtual time

The C application has two threads: the shell in `main()` at `NORMALPRIO` and Thread1 at
`NORMALPRIO-1`. `os.c` runs each on a host thread, but only one runs at a time: the scheduler
hands a baton (a semaphore) to one thread and waits until it reaches a hook point. Hook points:
`chThdSleep`, `__WFI()`, `osalThreadEnqueueTimeoutS`, `osalOsRescheduleS` when a higher-priority
thread is ready, and a console read with too few bytes. The order depends only on virtual time
and priorities.

- Time is a tick count (`CH_CFG_ST_FREQUENCY` 100000: 10 µs). It advances only when every
  thread is blocked, to the next event: a sleep deadline, or the audio block every 25 ticks
  after `initI2S` (48 frames at 192 kHz). Sleeps shorter than `CH_CFG_ST_TIMEDELTA` (2 ticks)
  last 2 ticks. No wall clock, no host randomness.
- The audio block holds what the Si5351 registers make, not what the firmware believes it set:
  every write to 0x60 also goes to `si5351_decode` (the board's 26 MHz crystal), and the block
  is `tone_dut_fill_exact` of its RF, harmonic pair and exact IF, or silence while CLK0 or CLK1
  is off or the IF is out of range. A frequency change takes several writes, so the block can
  hold a mixed state in between; the firmware's settle time covers it. In S1 to S3 the settled
  state is the requested frequency and an IF of exactly 12000 Hz, and every output is the same
  as with the firmware-state feed it replaced.
- At one tick: sleep deadlines (thread order), then the audio block (the I2S handler runs in
  scheduler context, as an interrupt), then every `__WFI()` thread wakes if anything happened.
  A console `send` wakes the console reader and `__WFI()` threads (the USB interrupt).
- The ready thread with the highest priority runs. Failures stop the run with exit 3: a sleep
  or `__WFI()` with the system lock held, a wait without it, more than two threads, a finite
  queue timeout, 50 million system-time reads without a hook point (a spin), and every
  peripheral use that slice 1 does not model (SD1, SPI2, I2C reads, DFU, reset).
- Each run has the limits below, runs with `setarch -R`, and runs in the run scope.

## Limits

Nothing grows without a bound (review R26). A scenario over a limit is refused before the run
(exit 2). A run that reaches a limit stops at once with exit 3: `events.log` gets a `FAIL` line
that names the limit, then the summary, and every output is written as it stands.

| Limit | Value (S1 uses) | Reached |
|---|---|---|
| Scenario file | 1 MiB | exit 2 |
| Directives after the header | 4096 (32) | exit 2 |
| One duration | 120 s, 12,000,000 ticks. The value is checked before and after the unit is applied, so nothing wraps | exit 2 |
| `ticks`: virtual time of the whole run | 120 s (2.39 s). A `run` directive's deadline is clamped to the limit, never formed past it | exit 3 |
| `switches`: hand-offs to a firmware thread | 5,000,000 (7,744) | exit 3 |
| `console`: console bytes, each direction | 32 MiB (155,832 out, 87 in) | exit 3, `cdc_pipe` error |
| `i2c`, `lcd`: trace bytes | 32 MiB each (147,254 and 59,596) | exit 3, model error |
| `events`: bytes of `events.log` | 8 MiB (1,630). The `FAIL` line and the summary are written past it | exit 3 |
| Wall clock, `REFAPP_TIMEOUT` | 120 s | systemd stops the scope; exit 143 |

The tick limit also bounds the audio blocks (one per 25 ticks). Two cases have no
deterministic limit: a thread that loops without a hook point and without reading the system
time, and a model that is still growing when the wall clock ends the run. The wall clock bounds
both. `refapp --limit NAME=N` lowers one run limit (1 to the value above); the limit controls
use it. `refapp --limits` prints the limits as JSON, and the manifest records them (`limits`).

The models latch their first error (`max_bytes` reached, or a request a model does not handle).
From then on they drop every record write, so a trace never has a gap or a partial last line.
The runner checks the models after each bus access. `tests/sim-models/test_limits.c` tests
this for `cdc_pipe`, `i2c_bus` and `lcd_ili9341`. The flash model keeps counts and no trace: pages erased, half-words written and failed calls.

**Run scope.** `run.sh` runs every program it builds through `scoped`: refapp, the ABI probes
and the model tests. `scoped` is `systemd-run --user --scope --collect` with `MemoryMax=6G`,
`MemorySwapMax=0`, `RuntimeMaxSec=REFAPP_TIMEOUT` and `TimeoutStopSec=5`. At the wall-clock
limit systemd stops the scope (SIGTERM, then SIGKILL 5 s later). `--collect` removes the unit
however the scope ends. An outer `timeout` guards only `systemd-run` itself, and `run.sh` stops
the unit again afterwards. Nothing runs without the scope. `check` reads `memory.max` and
`memory.swap.max` inside a scope, and runs a 100 s scenario with a 2 s limit: it must end with
exit 143 and leave no unit and no process. The manifest records the scope (`run_scope`).

## Device at tick 0

USB active (`USBD1` in `USB_ACTIVE`, the console is `SDU1`). Flash: 128 KiB at 0x08000000,
erased to 0xFF; the firmware names its save area, 0x08018000..0x08020000, through
`bus_flash_save_area`. With no valid record the firmware loads its defaults, `CALSTAT_APPLY` is clear and data is raw.
RTC: TR 0x00120000, DR 0x00265208 (2026-12-08 12:00:00), clocked from LSE; the registers do
not advance. Battery 4100 mV. No touch, no button. Backup registers 0. No SD card (MISO reads
0xFF). Output pins as `board.h` initializes them. The manifest states the same.

## Scenario format (`nanovna-scenario 1`)

One directive per line; `#` outside a string starts a comment. Strings are in double quotes
with `\r \n \t \\ \" \xHH`. Durations are integers with `us`, `ms` or `s`, must be a whole
number of ticks, and are at most 120 s. A scenario file is at most 1 MiB, with at most 4096
directives after the header (see "Limits").

| Line | Meaning |
|---|---|
| `nanovna-scenario 1` | Required first line |
| `scenario NAME`, `board F072`, `dut tone refl=X trans=Y` | Required, in this order, once. X and Y are the tone DUT's signed S11 and S21 factors, from -1 to 1 (`tests/sim-models/tone_dut.h`): open 1, short -1, load 0; thru 1, isolation 0 |
| `dut tone refl=X trans=Y` (after the header) | Change the tone DUT now, with the same values: the audio blocks filled from this tick on carry it, so the firmware sees it at its next sweep point. S3 sets the calibration standards with it |
| `run for DURATION` | Advance virtual time; the threads run meanwhile |
| `run until console-wait [limit DURATION]` | Run until the shell waits for console bytes that have not arrived (default limit 60 s; reaching it fails) |
| `send "BYTES"` | Put bytes into the console receive queue now |
| `frame NAME` | Write `NAME.rgb565` and `NAME.ppm` |
| `expect-capture` | The reply to the last send, which must be `capture\r`, is exactly 153,600 bytes and equals the framebuffer now |
| `expect-magnitude scan s11=X s21=Y tol=T` | The last send is `scan START STOP POINTS MASK\r` (text output); `s11` needs MASK bit 2, `s21` bit 4; the reply has exactly POINTS rows of strictly parsed decimals; every selected complex value has the magnitude within T |
| `expect-magnitude data s=X points=N tol=T` | The last send is a `data` command; exactly N rows of two decimals; every magnitude within T |
| `expect-complex scan s11=RE,IM s21=RE,IM tol=T` | As `expect-magnitude scan`, but every selected value lies within T of RE + j IM, as a distance in the complex plane: the phase is checked too |
| `expect-tone scan tol=T` | As `expect-magnitude scan`, but MASK must select the frequency and S11 or S21, and every selected value lies within T of the tone DUT's raw value at its row's frequency f, for the DUT set now: refl e^(+j f/1 MHz) and trans e^(+j f/2 MHz). The sign is the conjugate of `tone_dut.h`'s phi: `calculate_gamma` (`dsp.c:212`) forms samp × conj(ref) from (sum x cos, sum x sin) phasors |
| `expect-synth rf=HZ if=HZ harmonic=M/O [drive=T/L] tol=HZ` | The synthesizer as its registers stand now (`si5351_decode` of every write to 0x60, the board's 26 MHz crystal): the stimulus RF and the IF (negative when the LO is below the RF) each within T Hz, the harmonic pair (TX on harmonic M, LO on harmonic O), and with `drive=` the drive of CLK1 (TX) and CLK0 (LO) in mA (AN619 CLKx_IDRV: 2, 4, 6 or 8). Fails when CLK0 or CLK1 is off or no pair is within 500 kHz |
| `expect-reply "BYTES"` | The reply to the last send, anchored as below, is exactly BYTES; `""` for a command that prints nothing |
| `expect-flash record at=A size=N magic=M` | The N bytes at A lie in the save area; the first word is M, and the last word is the checksum of the words before it by the INVENTORY P-CHECKSUM rule (from zero: rotate left by one, add each little-endian word). A, N and M are decimal or `0x` hex; A and N whole words, N at least 8 |
| `expect-flash erased at=A size=N` | The N bytes at A lie in the save area and are all 0xFF |
| `end` | Required last line |

Unknown or repeated header directives, anything after `end`, a missing `end` and a scenario
over a limit are refused before the run (exit 2). The reply to a send is anchored at both ends: after the echo of the
line and the echoed CR LF, up to the prompt `ch> ` that ends the console output at the next
console-wait. It is never searched for inside binary data. An `expect-*` needs a console-wait
after its send. `expect-flash` reads the flash model when it runs; the save area comes from the
firmware at run time, so an address outside it fails the check rather than the reader. A failed
check is logged and the run exits 1 at the end; model and scheduler errors and reached limits
exit 3.

## Outputs

| File | Content |
|---|---|
| `console.bin` | Every byte the firmware wrote to the console: echo, prompts, text and binary replies |
| `NAME.rgb565` | 320 × 240, row-major from the top left, 2 bytes per pixel, high byte first, as RAMWR carries it; memory as addressed by CASET/RASET |
| `NAME.ppm` | The same as P6, channels left-aligned to 8 bits |
| `i2c.trace` | Header line, then one line per write: tick, 7-bit address, bytes; codec (0x18) page and selected input decoded |
| `lcd.trace` | Header line (tick unit, CRC-32/ISO-HDLC as `zlib.crc32`), then one line per command; RAMWR/RAMRD as window, pixel count, CRC |
| `events.log` | Header, each directive with its tick and result, the summary line (scheduler, LCD, I2C, flash, console counts) |
| `flash.bin` | The firmware's save area at the end of the run: `SAVE_FULL_AREA_SIZE` bytes from `SAVE_PROP_CONFIG_ADDR` (pinned `hardware.h`; F072 0x08018000..0x08020000: slots 0 to 4 of 6,144 bytes, then the config page at 0x0801f800). Written in every run since slice 2, as agreed with T11 for R33 F1; S1's sums gained this one line, 32 KiB of 0xFF |
| `SHA256SUMS` | sha256 of every file except itself and `manifest.json` |
| `manifest.json` | Sorted keys, final newline: baseline, scenario sha256, variant and flags, compiler, defines, float rules, sources, replaced code, patches, tick unit, device at tick 0, exit status, limits, run scope, bench status. No absolute path, no time: two runs of one variant give the same bytes |

The LCD model fails the run on a MADCTL write other than 0x28, the value init writes
(`lcd.c:447`), because slice 1 does not model the memory access order.

## S2: flash through the console

`scenarios/S2.scn`, from the erased flash: `recall 1` of an empty slot; `sweep 2000000 20000000 21`
and `save 1`; another sweep, then `recall 1` and `sweep` to read the range back; `saveconfig`;
`clearconfig` with a wrong key and with 1234; `recall 1` again; `save 0`; a frame. Every reply is
checked with `expect-reply`, and the flash after each write with `expect-flash`: slot 1 at
0x08019800 and slot 0 at 0x08018000 (4,252-byte `properties_t`, magic 0x434f4e54), the config
at 0x0801f800 (116 bytes, magic 0x434f4e56), all 32 KiB erased at boot and after the clear, and
slots 1 to 4 with the config page erased at the end. The addresses, sizes and magics are the
INVENTORY rows P-SLOTS, P-PROPS and P-CONFIG.

Result (`run.sh run O2`): all 17 checks pass; `flash_erases=23` (3 pages for each properties
save, 1 for the config, 16 for the clear) and `flash_programs=4310`: half-words written, 2,126
for each properties record and 58 for the config. The model counts half-words, not calls
(RM0091 3.2.2: one program operation per half-word), so the C glue's one call per record and
vna-core's calls of 32 half-words give the same count (agreed with T11 for review R33b,
finding C). Slot 0 and slot 1 hold the same record (checksum 0x3954ad68). A recall of an erased
slot prints `Err, default load` but keeps the current properties: `caldata_recall` returns
before its `memcpy`, and the `save 0` after the failed recall stores the 2 MHz to 20 MHz sweep.

C evidence for the MATRIX rows CMD-save, CMD-recall, CMD-saveconfig, CMD-clearconfig, P-CONFIG,
P-PROPS, P-SLOTS, P-CHECKSUM and RET-FLASH.

Control `flash-checksum`: the firmware's checksum rotates right by 30 instead of 31. The firmware
still verifies its own records, so its replies do not change; `flash.bin` and `events.log` must
change and the run must exit 1, because `expect-flash record` computes the documented checksum
itself.

## S3: calibration through the console

`scenarios/S3.scn`, from the erased flash, on one grid: 1 MHz to 10 MHz, 21 points.
`SWEEP_POINTS_MIN` is 21 (`nanovna.h`): `sweep` raises fewer points to 21, so a scan with
other points would read interpolated calibration data. The scenario runs:
1. `cal reset`.
2. The five standards, each set with a run-time `dut` line: open (`refl=1`), short (`refl=-1`),
   load and isolation (`refl=0 trans=0`), thru (`trans=1`). The port 2 factor is 0 while port 1
   is measured.
3. `cal done`, then `data 2` to `data 6`: Ed, Es, Er, Et (stored inverted) and Ex.
4. The calibrated scan of the test DUT (0.5 and 0.8), then `save 0`.
5. `cal off` and a raw scan; `recall 0`; the calibrated scan again; a frame.

Every reply is checked; `cal` alone lists the status bits that are set. Result (`run.sh run
O2`):
- All 24 checks pass: 15 replies, 5 `data` arrays, 3 scans and the slot 0 record.
- Ed, Es and Ex are exactly 0; |Er| and |Et| are within 3.2e-05 of 1.
- The calibrated scans lie within 4.5e-05 of 0.5 + 0j and 0.8 + 0j, so calibration removes the
  model's delay. The raw scan has magnitudes 0.5 and 0.8 within 3.4e-05, at the delay's phase.
- After `recall 0`, `cal` again reads `load isoln Es Er Et cal'ed` and the scan is calibrated.
- The frame shows -6.02 dB, 150 Ω and -1.94 dB.

The firmware's open model is ideal (`main.c` `eterm_calc_es`: the capacitance model is under
`#if 0`), so the model's ideal standards leave no residual error. The firmware reports the raw
phase as +f/1 MHz for S11 (`data 4` is e^(+j f/1 MHz)): the opposite sign to the model's
`phi`. A port's DSP must keep that sign; S1 and S3 record it byte for byte in `console.bin`.

C evidence for the MATRIX rows CMD-cal, CMD-data, CMD-scan, CMD-save, CMD-recall, P-PROPS (the
record with the calibration terms), ACQ-SWEEP (calibration applied in the sweep) and ACQ-DSP
(the raw phase sign). Not P-CAL: that row is the SD card CAL file, which S3 does not use.

Controls on S3, each with exit 1 and a changed `console.bin`, `events.log` and `flash.bin`:
- `cal-er-sign`: `eterm_calc_er` does not negate Er's imaginary part.
- `cal-et-inverse`: `eterm_calc_et` stores Et without the conjugate of its inverse.

Er and Et keep magnitude 1, so the `data` checks still pass and only `expect-complex` sees the
errors. Scenario control `complex-raw-phase` shows the same check failing on an uncalibrated scan
(deviation 0.9985).

## S4: stimulus and settings through the console

`scenarios/S4.scn`, from the erased flash, with the tone DUT at 0.5 and 0.8 until the last
part. The checks read the synthesizer from its registers (`expect-synth`) and the DUT through
the firmware's own scans (`expect-tone`). The expected values come from the C source: the
defaults (`main.c:1040-1043`, `config`), the reply formats, and the band table this build
selects (`__ZEETK__`, `nanovna.h:27`: band mode 2, `band_strategy_37H_SJWCH5351` in
`si5351.c`). The scenario runs:
1. `sweep`: the default range (50 kHz to 900 MHz, 101 points), a bad keyword (the usage text),
   a new range (1 MHz to 21 MHz, 21 points), and `frequencies`.
2. `freq 10000000`: CW pauses the sweep, and the synthesizer is still at 10 MHz 100 ms later.
3. `power`: the query; 0 and 3 set both outputs to 2 mA and 8 mA at once while paused; 7 means
   automatic (255), the table's 6 mA and 4 mA.
4. The ends of the range (ACQ-RANGE): 600 Hz, and 2 GHz on the 7/9 harmonic pair.
5. `threshold`: the query; 100 MHz is clamped to 260 MHz; 295 MHz stays on the fundamental and
   296 MHz goes to 3/5; then a scan across the default threshold (290, 300 and 310 MHz).
6. `offset`: 8000 Hz, then -12000 Hz (the LO below the RF), each with scans; then 12000 Hz.
7. `tcxo 27000000`: the firmware computes its dividers for a 27 MHz crystal while the board's
   is 26 MHz; then 30 MHz, which the firmware replaces with 26 MHz.
8. `bandwidth`: the query, then 100 Hz with a scan.
9. A new DUT (0.3 and 0.6) while the sweep is paused: `data` keeps the old values until
   `resume`, measures the new ones after it, and keeps them after `pause` and a third DUT.

Result (`run.sh run O2`):
- All 39 checks pass: 16 replies, 14 synthesizer states, 5 tone scans and 4 `data` arrays.
- Every decoded RF and IF equals the request to the millihertz the event prints, for example
  `rf 10000000.000 if 12000.000`. The pairs and drives follow the table: 1/1 with 6 mA and 4 mA
  up to 130 MHz, 3/5 with 6 mA and 6 mA at 296 MHz, 7/9 with 8 mA and 8 mA at 2 GHz.
- The raw values follow the DUT's formula within 4.4e-05 at every IF tried: 12000, 8000 and
  -12000 Hz, on the fundamental and on 3/5, and at 100 Hz bandwidth. S4's two scans of 290 MHz
  to 310 MHz, at +12000 Hz and at -12000 Hz, agree to 1.3e-7, 310 MHz on 3/5 included: the
  firmware's table turns with the sign of the offset (`generate_DSP_Table`), as the model's
  tone does.
- With `tcxo 27000000` the RF and IF are 9629629.630 Hz and 11555.556 Hz: 26/27 of the request.

C behaviour that S4 checks, which a port must keep:
- `offset` prints a negative offset with `%u`: `current: 4294955296` for -12000.
- A new threshold applies only at the next new frequency: `si5351_set_frequency` writes nothing
  when the frequency is already set, so 295 MHz stays on 1/1 after `threshold 100000000`.
- `power` above 3 is automatic, and below band 1's 32 kHz the drive is 2 mA, not the table's.

C evidence for the MATRIX rows CMD-sweep (the query, a bad keyword and the positional
arguments), CMD-frequencies, CMD-freq, CMD-power, CMD-offset, CMD-tcxo, CMD-threshold,
CMD-bandwidth, CMD-pause, CMD-resume, CMD-scan, CMD-data, ACQ-SWEEP (the synthesizer settings
decoded from the register writes, and the restored grid after `resume`), ACQ-RANGE (the range
ends, and the threshold clamp at its lower end only) and ACQ-DSP (the IF table follows the
offset, a negative one too). S4 is no evidence for RET-I2C: that is the retained STM32 I2C
driver, which `glue/app.c` replaces.

Controls on S4, each with exit 1:
- `synth-lo-below`: `si5351_set_frequency` puts the LO below the RF, while the DSP table stays
  at +12 kHz. The firmware's own state does not change, so the feed this oracle used before S4
  would have passed every scan. Now all 14 `expect-synth` checks fail (an IF of -12000 Hz
  decoded) and so do all 5 `expect-tone` checks (deviations up to 1.6: the conjugate of the
  DUT's raw values). Changed: `console.bin`, `events.log`, `i2c.trace`.
- `power-cw`: `set_power` no longer applies a new drive while the sweep is paused. Changed:
  `events.log`, `i2c.trace`.
- `threshold-clamp`: `cmd_threshold` stores the value unclamped. Changed: `console.bin`,
  `events.log`.

Eleven scenario controls cover the two new checks: six refusals (no `tol=`, a pair without a
slash, a pair member of 0, a drive of 3 mA, a negative RF, an extra key on `expect-tone`) and
five failures (the synthesizer before boot, an RF 1 Hz off, a wrong drive, a scan without the
frequency column, a DUT changed after its scan).

## Acceptance points (judged by agent-3609)

| Point | M1 result (`run.sh check`, 2026-12-08) |
|---|---|
| 1. Builds from cb6427c with only listed, reviewed patches | Pinned copy only; patches 0001-0004 (shared with T08b); dependency rule and its 2 negative controls pass; ARM comparison: 0001, 0002, 0004 unchanged, 0003 changed as declared |
| 2. S1 twice, O0 and O2: identical sha256 | Same `SHA256SUMS` for O2 twice, O0, and san; same manifest for O2 twice; equal to `expected/S1.SHA256SUMS` |
| 3. Capture equals the model framebuffer | `expect-capture`: 153,600 bytes equal |
| 4. 0.5 and 0.8 recovered within 1e-4 | `scan`: largest deviation 2.706e-05 (S11 and S21); `data 0`: 2.637e-05 |
| 5. Seeded shell string and font byte flagged | `shell-string` changes `console.bin`; `font-byte` changes all four frames, `console.bin` and `lcd.trace` |
| 6. Bench cross-check | BLOCKED: no NanoVNA bench on this host |

## What this cannot prove

- Anything `glue/app.c` replaces: `hardware.c` (ADC, DAC, EXTI, flash, GPIO, I2C, I2S, RTC
  drivers), `usbcfg.c` and the USB stack, and ChibiOS (scheduler, timers, queues). The
  firmware's calls into them are exercised; their own C is not.
- Device timing and other thread interleavings: a switch happens only at a hook point (ChibiOS
  preempts at any interrupt); interrupts happen only while every thread is blocked; SPI DMA
  finishes at once; busy-wait delays take no time (on the device `_delay_8t` is also empty).
- ARM float results: the host does not use `-ffast-math` and is not ARM software float, so
  float-derived digits and pixels can differ from the device at rounding boundaries. Patch 0004
  aligns the one expression known to matter (group delay); for F072 the image under Unicorn
  stays the float authority.
- `x % 0` elsewhere: patch 0003 covers the zero-span grid only. Any other remainder or division
  by zero that a later scenario reaches traps on x86-64 and needs its own patch entry.
- Synthesizer drive strength and CLK2 (the codec's clock): the DUT hears every enabled output
  at full level (`tests/sim-models/README.md`, "Known limits").
- Hardware behaviour of the panel, codec, synthesizer and USB beyond the models; I2C reads
  (none occur in the compiled code); RTC advance.
- Anything outside slice 1: SD card, touch, buttons, the preemptive scheduler, F303.

## Known limits of the models and the glue

The device models' own gaps are listed in `tests/sim-models/README.md`, "Known limits". T11
shares those models, so the gaps matter to both simulators. Two more gaps belong to this
oracle (review R26, Low notes; not fixed in slice 1):

- SPI (`glue/app.c`): the CR1 and CR2 control bits (SPE, BR, CPOL, CPHA, MSTR, DS, TXDMAEN)
  are ignored, and BSY and OVR are never set.
- `expect-capture` compares the capture reply with the panel model's own framebuffer. The
  model's tests check that framebuffer against the ILI9341 datasheet; nothing here compares it
  with a real panel.

## Line counts (S4)

`shim/` 434 (with `override/`), `glue/` 1935 (`runner.c` 1169, `app.c` 375, `os.c` 279, the
rest 112), `run.sh` 536, `tools/checks.py` 264. The shared models in `tests/sim-models/`: 980
with T11's `si5351_decode`, their tests 766, `check.sh` 39.

## Slice 2 plan (lead agent-3639, 2026-12-08)

In this order: S2 and S3 (above; S3 is for agent-3609's calibration milestone); S4 stimulus and
settings (above), with `tone_dut` fed from `si5351_decode` (agreed with T11 for R33 F4); S5 the
SD card only on the lead's word (agent-3642 since 19:51; the SD path has its own oracles, T09a
and T09b). Later:
conditions on firmware events ("one sweep done"), touch and buttons, F303, an RTC that advances
with virtual time.
