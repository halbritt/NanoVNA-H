# Whole-application C host oracle (T12a, slice 1)

**Status: M1, the first version that runs.** The layout and formats below follow the M0
proposal with the changes agent-3609 (acceptance owner) required in the M0 answer. The
outputs of S1 and `expected/S1.SHA256SUMS` are proposed for acceptance at M3.

This directory builds the C firmware of the baseline
`cb6427c9c20002ebe26efd55808e50daee837bce` (F072 configuration) into one host program,
`refapp`. The firmware talks to small bus-level device models. A line-based scenario drives the
console. Each run writes a console transcript, framebuffers, an I2C trace, an LCD bus trace, an
event log and a manifest. The outputs are integration references for T06, T07, T08 and T10.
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
| `check` | `build`; the run scope check; the model tests (with the sanitizers); S1 at O2 twice, at O0 and at san; compares all outputs and both O2 manifests; UBSan triage; compares with `expected/S1.SHA256SUMS`; 19 scenario controls; the limit controls; the 2 firmware controls; `arm`; prints the bench cross-check as BLOCKED. Exit 0 only if all pass |
| `arm` | The ARM object comparison of each patch entry |

Build output: `~/.cache/build/nanovna-rust-port/reference-app/<worktree>/` (`REFAPP_BUILD`
names another; `/tmp` and `/var/tmp` are refused). Nothing is written to the repository or to
`rust/fixtures`. `check` takes about 80 s on proximal.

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
| `models/` | `lcd_ili9341`, `i2c_bus`, `tone_dut`, `flash`, `cdc_pipe`: one `.c` and one plain `.h` each, no firmware header |
| `scenarios/S1.scn` | Scenario S1 |
| `expected/S1.SHA256SUMS` | The expected outputs of S1; a change is reviewed like a fixture change |
| `controls/*.patch` | Seeded firmware changes for the negative controls, each naming the outputs it must change |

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
   - `os.c`, `runner.c` and the models may read only `glue/`, `models/` and `/usr` headers.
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
USE_VERBOSE_COMPILE=yes`, pinned `arm-none-eabi-gcc` 8-2018-q4, ChibiOS from the pinned
`ChibiOS.7z`, sha256 checked) with and without the patch, alone. For `ARM-object: unchanged`
it requires the same `objdump -dr` and byte-identical objects after `--strip-debug`. For
`ARM-object: changes` it requires that the objects differ, so the header cannot go stale, and
that the header gives its argument by meaning. Result: 0001, 0002 and 0004 unchanged, 0003
changed as declared. S1 reaches neither 0003 nor 0004; its outputs did not change when they
were added.

ChibiOS: until the helper's `chibios` verb lands, `run.sh arm` unpacks `ChibiOS.7z` from the
pinned copy (`uvx py7zr==1.1.4`) into the build directory. It converts when the verb exists.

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
The runner checks the models after each bus access. `models/test_limits.c` tests this for
`cdc_pipe`, `i2c_bus` and `lcd_ili9341`. The flash model keeps counts and no trace.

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
erased to 0xFF, so the firmware loads its defaults, `CALSTAT_APPLY` is clear and data is raw.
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
| `scenario NAME`, `board F072`, `dut tone refl=X trans=Y` | Required, in this order, once |
| `run for DURATION` | Advance virtual time; the threads run meanwhile |
| `run until console-wait [limit DURATION]` | Run until the shell waits for console bytes that have not arrived (default limit 60 s; reaching it fails) |
| `send "BYTES"` | Put bytes into the console receive queue now |
| `frame NAME` | Write `NAME.rgb565` and `NAME.ppm` |
| `expect-capture` | The reply to the last send, which must be `capture\r`, is exactly 153,600 bytes and equals the framebuffer now |
| `expect-magnitude scan s11=X s21=Y tol=T` | The last send is `scan START STOP POINTS MASK\r` (text output); `s11` needs MASK bit 2, `s21` bit 4; the reply has exactly POINTS rows of strictly parsed decimals; every selected complex value has the magnitude within T |
| `expect-magnitude data s=X points=N tol=T` | The last send is a `data` command; exactly N rows of two decimals; every magnitude within T |
| `end` | Required last line |

Unknown or repeated header directives, anything after `end`, a missing `end` and a scenario
over a limit are refused before the run (exit 2). The reply to a send is anchored at both ends: after the echo of the
line and the echoed CR LF, up to the prompt `ch> ` that ends the console output at the next
console-wait. It is never searched for inside binary data. An `expect-*` needs a console-wait
after its send. A failed check is logged and the run exits 1 at the end; model and scheduler
errors and reached limits exit 3.

## Outputs

| File | Content |
|---|---|
| `console.bin` | Every byte the firmware wrote to the console: echo, prompts, text and binary replies |
| `NAME.rgb565` | 320 × 240, row-major from the top left, 2 bytes per pixel, high byte first, as RAMWR carries it; memory as addressed by CASET/RASET |
| `NAME.ppm` | The same as P6, channels left-aligned to 8 bits |
| `i2c.trace` | Header line, then one line per write: tick, 7-bit address, bytes; codec (0x18) page and selected input decoded |
| `lcd.trace` | Header line (tick unit, CRC-32/ISO-HDLC as `zlib.crc32`), then one line per command; RAMWR/RAMRD as window, pixel count, CRC |
| `events.log` | Header, each directive with its tick and result, the summary line (scheduler, LCD, I2C, flash, console counts) |
| `SHA256SUMS` | sha256 of every file except itself and `manifest.json` |
| `manifest.json` | Sorted keys, final newline: baseline, scenario sha256, variant and flags, compiler, defines, float rules, sources, replaced code, patches, tick unit, device at tick 0, exit status, limits, run scope, bench status. No absolute path, no time: two runs of one variant give the same bytes |

The LCD model fails the run on a MADCTL write other than 0x28, the value init writes
(`lcd.c:447`), because slice 1 does not model the memory access order.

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
- The DUT sees the frequency in firmware state (`si5351_get_frequency()`, `config._IF_freq`),
  not one decoded from the Si5351 register writes (see "Known limits of the models").
- Hardware behaviour of the panel, codec, synthesizer and USB beyond the models; I2C reads
  (none occur in the compiled code); RTC advance.
- Anything outside slice 1: SD card, touch, buttons, the preemptive scheduler, F303.

## Known limits of the models

T11 shares these models (see `tests/sim-models/` once they move there), so their gaps matter
to both simulators. Each model accepts some requests that the hardware refuses (review R26,
Low notes; not fixed in slice 1):

- SPI (`glue/app.c`): the CR1 and CR2 control bits (SPE, BR, CPOL, CPHA, MSTR, DS, TXDMAEN)
  are ignored, and BSY and OVR are never set.
- `lcd_ili9341`: SLPOUT, DISPON and COLMOD are recorded but change nothing. Traffic with RESET
  low is accepted. MADCTL need not be written. col0 > col1, row0 > row1 and an odd number of
  RAMWR bytes are accepted.
- `i2c_bus`: every address acknowledges. There is no start or stop condition.
- Flash (`bus_flash_map`, `flash`): all 128 KiB are mapped read-write. Stray writes succeed,
  and so do erases and programs of the code region (0x08000000 to 0x08017FFF).
- `tone_dut`: there is no 16-bit clamp. A `refl` or `trans` above 3.2767 overflows the samples.
- The DUT sees the frequency in firmware state, not the Si5351 register writes. A port that
  updates its state but programs the Si5351 wrongly still passes `scan` and `data`. A
  simulator built on these models must also compare `i2c.trace`.
- `expect-capture` compares the capture reply with the model's own framebuffer. Only the
  panel model's own tests check that framebuffer against the panel.

## Line counts (R26 fix)

`shim/` 434 (with `override/`), `models/` 655 and its test 129, `glue/` 1637 (`runner.c` 871,
`app.c` 375, `os.c` 279, the rest 112), `run.sh` 502, `tools/checks.py` 291.

## Slice 2 proposals (not in this slice)

Conditions on firmware events ("one sweep done"); the SD card model with FatFs; touch and
buttons; F303; an RTC that advances with virtual time; a Si5351 register decode to check the
frequency the firmware sets against `si5351_get_frequency()`.
