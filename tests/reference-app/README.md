# Whole-application C host oracle (T12a, slice 1)

**Status: M0 proposal.** The directory layout, patch-list form, scenario format and output
formats below are proposals sent to the acceptance owner (agent-3609). Nothing here is fixed
until agent-3609 agrees. No build script exists yet (M1).

This directory builds the unmodified C firmware at the baseline
`cb6427c9c20002ebe26efd55808e50daee837bce` (F072 configuration) into one host program. The
firmware talks to small bus-level device models. A line-based scenario drives the console. Each
run writes a console transcript, framebuffers, an I2C trace, an LCD bus trace and a manifest.
The outputs are integration references for T06, T07, T08 and T10. Slice 1 follows the V6 memo
(agent-3609, VERIFICATION.md section 7 at `67baf7f`) and nothing more.

## Proposed layout

| Path | Content |
|---|---|
| `run.sh` | The only entry point: `build`, `run`, `check` (M1) |
| `patches/series` | Ordered names of the patch-list entries |
| `patches/NNNN-<file>-<line>-<slug>.patch` | One unified diff per defect, against the baseline tree, with a header (below) |
| `patches/ubsan-triaged.txt` | UBSan reports accepted without a patch; the argument for each is in this README |
| `shim/` | Headers the firmware sees in place of ChibiOS and the HAL: `prelude.h` (force-included), `ch.h`, `hal.h`, `halconf.h`, `chprintf.h`; and `spi.h`, `hardware.h`, which include `../base/<name>` and redefine only the bus macros |
| `glue/` | Firmware-facing C. `app.c` includes `main.c` with `#define main firmware_main` and adapts firmware calls to the models. `os.c` is the main/Thread1 hand-off and virtual time. `runner.c` reads the scenario and writes the outputs |
| `models/` | Bus-level models, one `.c` and one plain `.h` each, no firmware header, pinned strict flags: `lcd_ili9341`, `i2c_bus` (trace and codec decode), `tone_dut`, `flash`, `cdc_pipe` |
| `scenarios/S1.scn` | Scenario S1 |
| `controls/` | Seeded changes for the negative controls: `shell-string.patch`, `font-byte.patch` |

Build output goes to `~/.cache/build/nanovna-rust-port/reference-app/<worktree>/` and never
to `/tmp` or the repository. Nothing is written to `rust/fixtures`.

## Baseline rule and patch list

`run.sh build` takes the firmware C only from the baseline commit, never from the working tree:

1. `git archive cb6427c` into `base/` (agent-3617's pinned-source helper replaces this step
   when it lands).
2. Check `base/` against the commit: every file's git blob id equals the one in
   `git ls-tree -r cb6427c`, and there are no extra files.
3. Make the build tree `farm/`: links to `base/`, the two `shim/` headers that replace
   `spi.h` and `hardware.h`, and copies of the files that a listed patch changes.
4. Apply `patches/series` in order with `git apply` (no fuzz, no offset).
5. Enforce: every firmware file the compiler reads is byte-identical to `base/`, except the
   files a listed patch changes. Those must equal `base/` plus the listed patches exactly.
   The compiler's dependency output (`-MD`) must name only `farm/`, `base/`, `shim/` and
   system headers. Any other difference fails the build.

Each patch file starts with a header that `git apply` ignores:

```
Patch-list entry: 0001
Location: plot.c:275 (cell_blit_bitmap, clip top)
Defect: what the C does, and why it is wrong or host-dependent
Host effect: what happens on x86-64 without the patch, with the evidence
ARM unchanged: the argument, with the instruction addresses in H.elf at cb6427c or an
  ARM object comparison of the file built with and without the patch
Reported: COMPAT.md note to agent-3610 (Cairn reference)
```

The patch-list hash in the manifest is the sha256 of `series` followed by each patch file in
series order.

**Entry 0001, `plot.c:275`** (from the spike): `bmp -= y*((w+7)>>3)` multiplies a negative
`int32_t` by a `uint32_t`, so the product is unsigned: 2^32 − |y|·stride. On the 32-bit target
the pointer subtraction wraps to `bmp + |y|·stride`, which is intended. H.elf at cb6427c (image
sha256 `87858bc2…`, `BASELINE.md`) has `muls r1, r4` at 0x08009754 and `subs r5, r5, r1` at
0x08009756. On x86-64 the pointer moves about 4 GiB back, and the spike's unpatched build faults
at `plot.c:278`. The patch casts the product to `int32_t`. That gives the same `bmp + |y|·stride`
on both targets.

**UBSan triage, not patched** (proposal): `plot.c:298` (`bmp[0]<<24` with `bmp[0]` ≥ 128) and
`plot.c:305,306` (`1<<31`) overflow `int` in a left shift. ISO C leaves this undefined, but GCC
documents that it does not treat signed `<<` as undefined: the result is the two's-complement
bit pattern (GCC manual, "Integers implementation"). That holds for GCC 8 (ARM) and GCC 15
(host), and `int` is 32 bits on both. Each result is then converted to, or masked with,
`uint32_t`, so both targets compute the same bits. The sanitizer build keeps UBSan on. It fails
on any report that is not one of these three locations.

## Compiler flags (proposal)

| Code | Flags | Reason |
|---|---|---|
| Firmware and `glue/app.c` | `-std=c11 -O0` or `-O2`, `-funsigned-char -fshort-enums`, `-fsingle-precision-constant -ffp-contract=off`, `-fno-strict-aliasing -fwrapv` | `arm-none-eabi-gcc` 8-2018-q4 for `cortex-m0` has unsigned `char` and 1-byte enums (checked: `sizeof(enum{A,B})` is 1 on ARM and 4 on the host). `-fsingle-precision-constant` is part of the program's meaning on ARM. `-ffast-math` is left out: its effect depends on optimization decisions, so `-O0` and `-O2` could disagree. The F072 float authority stays with the image under Unicorn |
| Models | `-std=c11 -O2 -ffp-contract=off`, the same in every build | The spike's 4e-5 difference came from a model built with the firmware's float flags |
| Host side of `os.c` and `runner.c` | `-std=c11`, no firmware header | They use the C library (ucontext, stdio) and must not see `-fshort-enums` |

The firmware is built with the F072 defines of the `Makefile` (`-DARM_MATH_CM0 -DVNA_AUTO_SELECT_RTC_SOURCE`, `VERSION` as in
the baseline images, `1.2.50-37-gcb6427c`) where they compile on the host. M1 records each
define it keeps or drops.

## Two threads and virtual time (proposal)

The C application has two threads: the shell in `main()` at `NORMALPRIO` and Thread1 at
`NORMALPRIO-1` (`main.c:3694`). There is no shell thread (`VNA_SHELL_THREAD` is commented out,
`main.c:37`). `os.c` runs the real `firmware_main()` and the real `Thread1` as two coroutines on
one host thread. A thread gives up the processor only at a hook point: a sleep, `__WFI()`, a
console read with an empty queue, the wait in `osalThreadEnqueueTimeoutS`, and
`osalOsRescheduleS` when it wakes the higher-priority shell. When the shell becomes ready, it
runs at the next hook point. Time is a virtual tick count (`CH_CFG_ST_FREQUENCY` = 100000,
`chconf.h:51`, 10 µs per tick). It advances only to the next event: a sleep deadline, the audio
block interrupt every 25 ticks once I2S is started (192 kHz, 48 samples per block,
`nanovna.h:129,134`), or a console byte arriving. There is no wall clock and no host randomness.
The audio interrupt handler runs on every block, as on the device. It does nothing while
`wait_count` is zero (`main.c:1197-1198`).

## Scenario format (proposal)

One directive per line. `#` starts a comment. Tokens are separated by spaces. Strings are in
double quotes with the escapes `\r \n \t \\ \" \xHH`. Durations are integers with `us`, `ms`
or `s`, in virtual time.

| Directive | Meaning |
|---|---|
| `scenario NAME` | First line. Outputs go to `<out>/<opt>/NAME/` |
| `board F072` | Only F072 in slice 1 |
| `dut tone refl=0.5 trans=0.8` | Tone DUT: reflection and transmission magnitudes; phase −f/1 MHz and −f/2 MHz rad as in the spike |
| `run for DURATION` | Advance virtual time; the threads run meanwhile |
| `run until console-wait [limit DURATION]` | Run until the shell blocks reading the console with an empty queue, then stop everything there. Default limit 60 s; reaching it fails the run |
| `send "BYTES"` | Put bytes into the console receive queue at the current virtual time |
| `frame NAME` | Write the framebuffer now as `NAME.rgb565` and `NAME.ppm` |
| `expect-capture` | Check: the reply to the last `capture` command equals the framebuffer now |
| `expect-magnitude CMD s11=X s21=Y tol=T` | Check: in the reply to the last `CMD` (`scan` or `data`), every complex value has the given magnitude within T |
| `end` | Optional last line |

A failed `expect-*` or limit stops the run with a nonzero exit status and a message.
Conditions on internal firmware events (for example "one sweep done") are not in slice 1; they
are a slice 2 proposal.

## Outputs (proposal)

| File | Content |
|---|---|
| `console.bin` | Every byte the firmware wrote to the console, in order: echo, prompts, text and binary replies (`capture`) |
| `NAME.rgb565` | 320 × 240 pixels, row-major from the top left, 2 bytes per pixel, high byte first (R5 G6 B5), as the panel receives them in RAMWR. Memory as addressed by CASET/RASET; MADCTL is not applied. The `capture` reply uses the same bytes |
| `NAME.ppm` | The same image as P6 with 8-bit channels (5 and 6 bits left-aligned); for viewing |
| `i2c.trace` | One line per transaction: tick, address, bytes in hex; codec writes decoded (page, register, selected input channel) |
| `lcd.trace` | One line per command: tick, command, parameter bytes; a RAMWR or RAMRD stream as its window, pixel count and CRC-32 |
| `events.log` | Each directive with its tick, the bytes sent, and the result of each check |
| `SHA256SUMS` | sha256 of every output above (`sha256sum -c` format) |
| `manifest.txt` | Scenario sha256, baseline commit and tree id, patch-list hash and entries, compiler version, flags per code class, optimization level, the command line |

`run.sh check` compares `SHA256SUMS` from two runs at `-O0` and two at `-O2`; they must be
identical. The manifest differs by design (it records the optimization level).

## Acceptance points (from the memo; judged by agent-3609)

1. It builds from cb6427c with only the listed, reviewed patches.
2. S1, run twice and at `-O0` and `-O2`, gives an identical sha256 for every output.
3. `capture` over the console equals the model framebuffer.
4. The model's 0.5 and 0.8 magnitudes are recovered within 1e-4.
5. A seeded change to a shell string or to a font byte is flagged. Both are runnable negative
   controls: `run.sh check` builds each seeded variant (allowed only in control mode), runs S1,
   and passes only if the outputs differ from the clean run.
6. The bench cross-check is BLOCKED until the F072 unit runs cb6427c.

## What this cannot prove

Real timing; thread interleavings other than switches at hook points (ChibiOS can preempt
anywhere); ARM float results (the host is not ARM software float; for F072 the image under
Unicorn stays the authority); hardware behaviour of the panel, codec, synthesizer and USB;
anything outside slice 1 (SD, touch, buttons, the preemptive scheduler, F303).

## M0 evidence (2026-12-08)

The spike was copied unchanged to `~/.cache/build/nanovna-rust-port/t12a/spike-copy`
(sha256 of each file in `spike-copy.SHA256SUMS`) and rebuilt there from `git archive cb6427c`
with `cc` 15.2.0:

| Command | Result |
|---|---|
| `spike-copy/build.sh ~/.cache/build/nanovna-rust-port/t12a/spike-app` | rc 0, 4.2 s; `transcript.txt`, `boot.ppm`, `main.ppm`, `after_scan.ppm` byte-identical to the spike's `SHA256SUMS` |
| `spike-copy/build.sh --asan …/spike-asan` | rc 0, 10.3 s; UBSan at `plot.c:298:32`, `305:24`, `306:24` only; the four outputs are identical to the `-O2` run |
| `spike-copy/build.sh --unpatched …/spike-unpatched` | rc 1; ASan SEGV at `plot.c:278` in `cell_blit_bitmap`, address about 2^32 below the image |
