# Shared device models

Plain-C bus-level models of the NanoVNA-H devices. The C host oracle (`tests/reference-app`,
T12a) and the Rust simulator (T11) both use them. The lead decided the layout in the T11 M0
acceptance, point 4: one model per device, plain C, and a test for each model against a
datasheet fact or a device fixture, not only against the firmware.

```
tests/sim-models/check.sh [BUILD_DIR]
```

`check.sh` builds every `test_*.c` with every model, using the strict host flags plus ASan and
UBSan. It runs each test in a user scope: `MemoryMax=6G`, `MemorySwapMax=0`, and a 60 s
wall-clock limit that systemd enforces. `tests/reference-app/run.sh check` runs it. The build
goes under `~/.cache/build/nanovna-rust-port/sim-models/<worktree>`, never under `/tmp`.

## Rules for a model here

- One `.c` and one plain `.h` per device. No firmware header, no global state, no enum types
  in the interface (the firmware side builds with `-fshort-enums`), fixed-width types.
- It builds with `-std=c11 -O2 -ffp-contract=off -fno-strict-aliasing -Wall -Wextra -Werror`.
- **Byte limits.** A model with a growing buffer has `size_t max_bytes` and
  `const char *error`. Init sets `max_bytes` to `SIM_MODEL_MAX_BYTES` (32 MiB). A caller may
  lower it after init. The first write past the limit is dropped and latches `error`. Every
  later record write is dropped too, so a record never has a gap or a partial last line. The
  caller must check `error` and fail its run. `test_limits.c` tests these rules.
- **Its own test.** Each model has a `test_<model>.c`, and each check in it names the section
  of the document it follows (see References).
- A change that alters the oracle's S1 outputs needs a reviewed change to
  `tests/reference-app/expected/S1.SHA256SUMS`, and `tests/reference-app/run.sh check` must
  still pass. Add a variant as a new model or as a new init option, so the defaults stay
  byte-identical.

agent-3626 (T12a) owns the five models below. agent-3629 (T11) adds `si5351_decode`.

## Models and the facts their tests check

| Model | Device | What it models | Facts its test checks |
|---|---|---|---|
| `cdc_pipe` | USB CDC console (`SDU1`) | Byte pipe in both directions; queue reset | ChibiOS HAL: `hal_buffers.c` (byte-queue order); `hal_serial_usb.c:284-304`, `sduDisconnectI()` and `sduConfigureHookI()` reset the input queue |
| `i2c_bus` | I2C1 with the TLV320AIC3204 codec at 0x18 | One trace line per write; the codec's page, and the receiver that P1_R55 routes to the right MICPGA | SLAA557 2.8.1 (address 0011000, auto-increment), 5.2.1 and 5.3.1 (page select), 5.2.52 (P0_R55 is not routing), 5.3.29 (P1_R55 bits) |
| `lcd_ili9341` | ILI9341 panel on SPI1 | CASET, PASET, RAMWR, RAMRD; framebuffer as addressed; trace with CRC-32 | ILI9341 V1.11 7.6.2 (pages 63-64: 16-bit write, 18-bit read after a dummy byte), 8.2.20 and 8.2.21 (parameters, reset defaults), 8.2.22 (another command stops RAMWR; reset keeps memory), 8.2.24, 9.3 (page 208: address counters) |
| `flash` | STM32F072 internal flash | Page erase, half-word programming, PGERR; counts pages erased, half-words written (one program operation each, so the count does not depend on how the caller splits a buffer) and failed calls | RM0091 Rev 10 2.2.1 (little endian), 3.2.1 Table 5 (2 KB pages), 3.2.2 (16 bits at a time, its 0x0000 exception, page erase), 3.5.4 (PGERR: not 0xFFFF) |
| `tone_dut` | An ideal device under test behind the codec | Reference tone on the left, the routed receiver on the right, by its documented formula; signed factors, so a short is -1. `tone_dut_fill_exact` takes the IF that `si5351_decode` recovers, as a signed exact fraction: a negative IF (LO below RF) turns the tone the other way, and both channels are silent while an output is off or the IF is under 1 Hz or at least fs/2 | SLAA557 2.6.3 (I2S: left, then right) and 5.3.29 (routing to the right MICPGA); the formula is measured with a DFT, not recomputed. The exact feed: equal to `tone_dut_fill` bit for bit at a whole-hertz IF, the negative-IF phase measured with the DFT, a half-hertz IF negating every sample after one second, the silence cases |

Each test was checked against seeded faults in a scratch copy of the models, and all 19 were
caught: I2C receivers swapped, page ignored, no auto-increment; LCD page wrap lost, reset
clears memory, read byte order; PGERR rule dropped, erase of one half-word instead of a page,
programs counted per call instead of per half-word (3 of 22 checks fail);
queue reset ignored; tone channels swapped, wrong phase; and in `tone_dut_fill_exact`: a
negative IF not turned, a sub-hertz IF and an IF of fs/2 not silent, outputs off ignored, the
IF cut to whole hertz, channels swapped, input 1 reading the S11 factor.

## References

The documents are not stored here (vendor copyright). Download them and compare the sha256:

| Document | Source | sha256 |
|---|---|---|
| TI SLAA557, TLV320AIC3204 Application Reference Guide, November 2012 | `https://www.ti.com/lit/an/slaa557/slaa557.pdf` | `ffacc36454002e391efe2db43cff1a8714306743fa1f573ce2eec9e840aea387` |
| ILI9341 datasheet V1.11 (ILI Technology) | `https://cdn-shop.adafruit.com/datasheets/ILI9341.pdf` | `a9bbfdf6d078f54a6aca7a56cba91246905358d3a4ed738817bfd3f582b5741c` |
| ST RM0091 Rev 10, May 2022 | `https://www.st.com/resource/en/reference_manual/rm0091-stm32f0x1stm32f0x2stm32f0x8-advanced-armbased-32bit-mcus-stmicroelectronics.pdf` | `62e6ccbdcbc1be14db6a08936759021261a53282955616d95a0dfe301c081ae0` |
| ChibiOS HAL | `ChibiOS.7z` in the pinned copy (`rust/checks/c-baseline`): `os/hal/src/hal_serial_usb.c`, `os/hal/src/hal_buffers.c` | archive `11eb00d15bc69f29e3f17f1053dc4bb5801ab031656f3e614a07e3d2d0dc21cb` |

## Known limits

Each model accepts some requests that the hardware refuses, or leaves out a behaviour. Review
R26 listed most of these as Low notes. They are not fixed in slice 1.

- `cdc_pipe`: ChibiOS also resets the output queue on configuration and disconnection. The
  model does not, so bytes the device wrote before a reconfiguration stay in the transcript.
- `i2c_bus`: every address acknowledges, and there is no start or stop condition. IN2R and
  IN2L routing is ignored. When both receivers are routed, the real MICPGA sums them, but the
  model selects no input.
- `lcd_ili9341`: SLPOUT, DISPON and COLMOD are recorded but change nothing. Traffic with RESET
  low is accepted. MADCTL need not be written, and a MADCTL value other than
  `madctl_expected` sets `error`, because the memory access order (B5 to B7) is not modelled.
  The framebuffer is 320 × 240 as addressed, and columns past 0xEF are not ignored when B5 is
  0 (8.2.20, note 1). col0 > col1, row0 > row1 and an odd number of RAMWR bytes are accepted.
  The low R and B bits of a RAMRD byte are zero (the panel fills them from its look-up table).
  RDDID reads zero, not the panel's ID. Memory starts at zero (the panel's is random, 8.2.22).
- `flash`: the caller maps the memory. The oracle maps all 128 KiB read-write, so stray writes
  succeed, and so do erases and programs of the code region (0x08000000 to 0x08017FFF). An odd
  address is refused, where the CPU would fault on the unaligned access.
- `tone_dut`: there is no 16-bit clamp. A `refl` or `trans` above 3.2767 in magnitude overflows
  the samples. The reference-app reader refuses factors outside -1 to 1 (a passive DUT), in the
  header and in run-time `dut` lines.
  `tone_dut_fill` takes its frequency from its caller. The oracle feeds `tone_dut_fill_exact`
  from `si5351_decode` instead, so a firmware that programs the Si5351 wrongly measures the
  wrong values. Drive strength and CLK2 (the codec's clock) are not modelled: the DUT hears
  every enabled output at full level, and the codec samples even with CLK2 off.
