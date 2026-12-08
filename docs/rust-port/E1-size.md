# F072 fixed-cost and stack measurements

## First synchronous A10 implementation

At `af7fd267b478d7f473e6c71672401f88159ca2b4`, the F072 fixed boundary **F is 28,546 bytes**, 4,546 above the 24,000-byte gate and 2,582 below the earlier scheduler boundary. The committed A10 signatures are `212adf9353a7cbf00014cd6269c875eb995240eb`. T09a's provisional `635b5fdcc791e7b496aa204990b6b32f1785f750` supplies the sole FatFs archive and disk-hook implementation. R11 requires a change to those signatures. These numbers record the implementation before that change.

| Linked image | Flash, bytes | Fixed static main SRAM, bytes | Free main SRAM after both reserved stacks and DFU, bytes |
|---|---:|---:|---:|
| F072 blocking boot | 22,956 | 5,716 | 8,220 |
| F072 with all board methods | 29,264 | 5,732 | 8,204 |
| F072 with all methods and retained C `-Os` | 28,704 | 5,732 | 8,204 |
| F303 blocking boot | 23,380 | 6,020 | 32,504 |
| F303 with all board methods | 30,104 | 6,044 | 32,480 |

The F072 full link keeps a 2,264-byte synthetic caller. DWARF attributes 718 of those bytes to `probe.rs`, 1,008 to `peripherals.rs`, 388 to `spi.rs`, 110 to the storage wrappers, 8 to `Flash::read` and 32 to unknown locations. F subtracts the 718 caller bytes. Both normal and line-table builds yield SHA-256 `de719b1235e75240ad470015075992adaac8201865c2e2d95a430ff88420ea0c` for the load binary. Retaining the same GNU arithmetic but compiling the retained C with `-Os` saves 560 bytes. The caller still accounts for 718, giving **F = 27,986** under that selection. The gate stays at 24,000.

The retained C FatFs members contribute **5,894 bytes on F072**, all from `ff.o`. F303 links 10,029 bytes from `ff.o` and 1,186 from `ffunicode.o`. These are included once in the flash totals and in F. Each final ELF defines all six disk hooks exactly once and has zero undefined symbols. `libretained.a` contains neither FatFs object. The final map places them in the `vna-fatfs` rlib. The older `size-report` classifier groups those members under “Other Rust.” Read the `ff.o` and `ffunicode.o` input sections to recover their individual contributions. The F072 full link also contains 5,900 bytes of GNU arithmetic, 3,926 of USB, 2,332 of HAL/USART and 2,006 of `hardware.o`.

### Cost of the F072 adapters

The first two numeric columns count linked input sections, including identifiable initializers. The third counts attributed instructions in the synthetic caller. Common read/write code appears once. The measurements exclude original C peripheral drivers and FatFs code in the table above. Compiler folding prevents an exact division of every byte by method.

| Operation | New C | Named Rust | In caller | Work charged here |
|---|---:|---:|---:|---|
| SPI and display D/C | 796 | 144 | 388 | DMA setup 196 B, bounded join 200 B, cancellation 80 B. Selection and initialization are 72 B each. The 72-byte transfer loop splits large buffers. Full cells use one DMA submission. |
| I²C | 408 | 24 | 14 | The 184-byte phase loop selects read/write, repeated START, STOP and 255-byte reloads. The 80-byte flag wait detects NACK, timeout and bus errors. The 144-byte coordinator recovers the controller. |
| USB CDC | 112 | 140 | 30 | Connected and queue capacity checks, reset, and a 140-byte partial-write/stall path. R11 moves the stall policy to the console. |
| USART | 80 | 0 | 58 | Baud divisor validation, reset and timed queue operations. |
| Shared stream reads/writes | 100 | 164 | 0 | Both transports share the 62-byte reader and 102-byte writer. The writer limits packet size and preserves the accepted prefix on disconnect or timeout. |
| RTC and backup registers | 188 | 116 | 332 | Calendar validation uses 116 B. Date and time encoding, trim/output control and both backup register switches account for most of the rest. |
| Flash and firmware view | 148 | 0 | 234 | Halfword programming checks erase state, clears errors and verifies each write. The inlined range, alignment and original-halfword tests protect both views. |
| Input edges | 0 | 238 | 114 | Timestamped queue with overflow detection, 88 B of initial data, and the queue borrow and interrupt entry code. |
| FatFs hooks and Rust mount | 0 | 518 | 110 | The 144-byte ioctl checks command-specific buffer formats. Sector read/write are 84 B each and install the active backend while validating the sector slice. Includes the Rust `strchr`, mount/drop and workspace access. |
| Audio | 108 | 132 | 0 | The DMA copy and IRQ together check the completed half, sequence and errors before calling the sink. The 48-pair snapshot has interrupt-stack cost. |
| GPIO | 164 | 0 | 28 | The 68-byte mode setter drives the level before changing mode. Its 24-byte mode table is included. |
| ADC and touch watchdog | 68 | 0 | 32 | Signed battery result, channel dispatch, watchdog control and interrupt masking. |
| Monotonic and sleep | 24 | 116 | 0 | The 52-byte tick extension and 64-byte bounded delay implement the initial `u64` signature. |
| DAC | 22 | 0 | 20 | Channel and 12-bit range checks. |
| System control | 40 | 0 | 22 | F072 UID, reset, DFU and idle. |
| Stack and interrupt-mask checks | 68 | 0 | 0 | Two sentinel reads and the ChibiOS mask check. |

A further 132 in-caller bytes have `peripherals.rs` as their source without a line number. They remain in F, along with the 32 bytes for which DWARF provides no project source. The C board entry has 200 bytes and the Rust bring-up loop has 212. Linked library inputs, other support and alignment remain in the measured binary.

### E5 on the blocking entry

`rust/run stack` boots the linked F072 measurement image, enters the fixture's modal wait from the instrument loop, and supplies `F` through the CDC read. The command mounts a FAT12 volume, creates a 953-byte file, syncs and closes it, reopens it, seeks to byte 101, verifies the remaining 852 bytes, checks its directory entry and deletes it. The instruction path includes the Rust volume and SD driver, all retained FatFs code reached by the command and the board SPI/DMA adapter. Only the card on the wire, USB input and peripheral timing are modeled. The fixture counted nine physical-sector commands in each direction on the modeled card.

| F072 stack observation | Bytes |
|---|---:|
| PSP, direct FatFs calls with scripted disk hooks, largest (`f_unlink`) | 320 |
| PSP, nested modal/console/file/SD path from the board loop | 1,296 |
| PSP including up to 36 bytes for initial exception entry | 1,332 of 1,792 |
| MSP, bring-up audio handler | 244 |
| MSP, audio plus nested exception frame and TIM2 / USART1 | 320 / 328 of 640 |

The modeled nested command leaves **460 PSP bytes** and the nested IRQ fixture leaves **312 MSP bytes**. The stack-only image uses 5,740 static bytes including the shared workspace, audio DMA, idle thread and instrumentation. After reserving both complete stacks and the 16-byte DFU window it has 8,196 unallocated bytes for later application integration. The production UI, console, DSP sink and application storage are still needed for whole-device E5 acceptance. Physical stack high-water, USB traffic and IRQ preemption await bench verification.

### Reproducing A10

At `af7fd26`, run `rust/run check`, `rust/run negative`, `rust/run boot`, `rust/run e1`, `rust/run e1-h4` and `rust/run stack`. `BOOT_PYTHON` selects the Unicorn 2 environment. Run `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only rust/run e1` with its own `CARGO_TARGET_DIR`. Pass the resulting ELF and `firmware.map` to `rust/checks/size-report ELF ARM_BIN --map MAP --glue --probe-lines`. Rebuild under another target directory with `VNA_C_SIZE=1` to measure the size-optimized retained C selection.

## Earlier revision 3 and blocking control at df98c14

The measurements and commands below describe the historical `df98c14` checkout. Its original runtime and comparison build features are available at that revision.


The revision 3 board image at `f58d57c38ed36a05bf613794615c29027aa04067` uses **24,500 flash bytes at boot**. E1 allows 24,000 for all fixed code. A link that also keeps the board methods uses 32,320 bytes. Removing the instructions attributed to its synthetic caller gives an estimated **31,128 bytes**, 7,128 over the allowance. The blocking-loop experiment uses **23,072 bytes at boot**. Its 928 remaining bytes must cover the fixed methods still discarded by the linker. E1 therefore remains open. The C firmware at `cb6427c9c20002ebe26efd55808e50daee837bce` occupies 96,404 of 98,304 bytes. [C baseline](BASELINE.md)

Keep the original ChibiOS startup, HAL, USB implementation, FatFs configuration and GNU arithmetic for the next integrated measurement. The one-thread blocking loop has the smallest retained-C boot image measured with stable Rust and GNU arithmetic. A board-wide change needs the campaign concurrency decision. The compiler comparison below does not establish a need to change the workspace toolchain.

## What the linker includes

Flash is the distance from the first to the last file-backed load byte, including alignment and SRAM initializers. Static SRAM extends through `__ram0_free__` after deducting PSP and MSP. The unallocated heap span costs zero static bytes. The boot image roots the F072 FatFs operations and the C baseline's arithmetic surface for later application use. The full probe adds dynamic bus, stream, flash, clock, analog, RTC, SD-hook and system operations. It also reaches both console resets, the signed battery read and the LCD D/C operation. The measured HAL and board implementations are from `f58d57c`. The additional link roots live in `rust/boards/retained/probe.rs`. H4 links its own USB driver, hardware configuration and hard-float ABI.

| Linked flash owner, bytes | Baseline H, whole instrument | R3 boot | Full probe | Blocking boot |
|---|---:|---:|---:|---:|
| Startup, vectors, board | 800 | 760 | 800 | 760 |
| ChibiOS kernel, CPU port, OSAL | 1,429 | 1,308 | 1,336 | 1,308 |
| HAL and USART | 2,332 | 2,312 | 2,332 | 2,312 |
| USB and descriptors | 3,926 | 3,926 | 3,926 | 3,926 |
| FatFs | 5,918 | 5,894 | 5,894 | 5,894 |
| GNU arithmetic | 5,828 | 5,880 | 5,900 | 5,880 |
| newlib | 104 | 98 | 98 | 90 |
| Original hardware.o | 2,158 | 1,224 | 2,006 | 1,224 |
| New board_glue.o | — | 636 | 1,630 | 760 |
| New spi_bus.o | — | 72 | 532 | 72 |
| Rust entry, scheduler and clock | — | 1,394 | 1,390 | 232 |
| embassy-sync | — | 64 | 64 | 0 |
| critical-section named sections | — | 60 | 88 | 0 |
| Panic | — | 26 | 34 | 18 |
| Rust peripheral methods | — | 180 | 1,564 | 0 |
| Rust SPI and disk hooks | — | 108 | 1,380 | 108 |
| Other Rust, callbacks and shared constants | — | 483 | 560 | 429 |
| Synthetic caller, including inlined methods | — | 0 | 2,688 | 0 |
| Alignment and synthesized sections | 36 | 75 | 98 | 59 |
| Remaining C application, streams, fonts and tables | 73,873 | — | — | — |
| **Total linked flash** | **96,404** | **24,500** | **32,320** | **23,072** |
| Static SRAM | 15,312 | 5,800 | 5,872 | 5,648 |

Release and release-with-line-tables produced identical full-probe binaries (SHA-256 `67da807c114aea30d02bce906cd601dd0b7ddae071c11fb4e3bab1f9fbc3f95a`). DWARF assigns 1,192 bytes inside the caller to the probe, 1,008 to peripheral methods, 440 to SPI, and 34 to disk hooks. Fourteen bytes remain unassigned. Charge each inlined standard-library routine to its innermost board or HAL caller. Subtract the 1,192 probe bytes once and keep the unassigned bytes. Whole-symbol subtraction would also remove real methods. Either estimate depends on this particular LTO link. A final full-application link can change inlining and reachability.

### Board glue by operation

These are subsets of the preceding table. They combine named Rust and C adapter sections, excluding original implementations in hardware.o, the ChibiOS libraries and FatFs. A zero denotes an operation with no separately linked section in that image. The inlined operations in the full caller are additional.

| Operation | R3 boot | Full probe | Reason for the full-probe cost |
|---|---:|---:|---|
| SPI, DMA, display D/C | 72 | 1,496 | Peripheral setup, chip/clock changes, safe 32-byte staging, timeout, cancellation, async and blocking paths |
| Clock and readiness | 960 | 948 | Live tick extension, registration, virtual alarm and masked readiness checks |
| I²C | 0 | 872 | NACK/error/timeout paths, repeated START, reload above 255 bytes, cancellation |
| CDC and UART | 0 | 760 | Partial transfers, disconnection, reset and read/write suspension |
| FatFs hooks | 108 | 428 | Borrow, five media callbacks plus timestamp, count validation and reentrancy guard |
| RTC | 0 | 212 | Calendar validation, BCD, backup, output and trim |
| Audio | 208 | 208 | Snapshot of a DMA half, overrun/sequence detection and sink handoff |
| Input edges | 126 | 158 | Bounded ring, overflow, timestamps, IRQ entry points |
| Flash | 0 | 148 | Halfword range, erased-value check and program/verify loop |
| GPIO | 0 | 140 | Mapped pins, mode, output level and input read |
| ADC and watchdog | 16 | 68 | Channel selection and first-hit interrupt masking |
| Stack and lock checks | 68 | 68 | Two sentinel reads and nested-lock fault path |
| System control | 0 | 40 | Reset and DFU entry |
| DAC | 0 | 22 | Checked code/channel and register write |

F072 links zero compiler-builtins arithmetic in the default image. The map names GNU libgcc as owner of the arithmetic sections. Relative to the baseline ELF, the exported EABI names added are `memcpy`, `memcpy4` and `memcpy8` (aliases of one 8-byte newlib routine) and `uread4`, `uwrite4`, `uread8` and `uwrite8` (one 120-byte libgcc input, with a call to `uwrite4` visible in disassembly). Each name has the `__aeabi_` prefix. All baseline EABI names remain available. No new IEEE double arithmetic was introduced. The forced `f2d` and `d2f` conversions reproduce the baseline arithmetic roots.

### F072 seam symbols

GNU `nm -S -P --size-sort` gives the following linked symbol sizes. R3 refers to the full boundary probe. Retained C function sizes count once in their original library rows above. C `main` initializes the complete instrument. The small boot program exercises only board initialization, a timed wait and a pulse or an echo.

| Symbol or directly related group | C H.elf bytes | R3 bytes | Blocking boot bytes or scope |
|---|---:|---:|---|
| `main` and Rust application entry | 892 | 208 + 428 | 208 + 232 |
| `i2s_lld_serve_rx_interrupt` and new snapshot helper | 168 | 100 + 108 | 100 + 108. The helper takes a stable DMA snapshot and checks for a crossed half. DSP has a separate scope. |
| `handle_button_interrupt` / `handle_touch_interrupt` | 16 / 16 | 18 / 16 | 44 / 40 for latching input flags. The R3 ring has separate shared helpers. |
| `disk_initialize` / `disk_status` / `disk_ioctl` | 268 / 24 / 60 | 64 / 60 / 64 | C includes SD protocol. The R3 figures dispatch to the card implementation. |
| `disk_read` / `disk_write` / `get_fattime` | 124 / 152 / 8 | 92 / 92 / 10 | Link-time hooks in the boot image have no mounted card. |
| `shell_reset_console` and its USB / USART operations | 92 | 52 + 36 | New C shims. C also switches the shell stream. |
| `shell_update_speed` and `vna_uart_baud` | 24 | 32 | The board wrapper also checks the CPU lock state. |
| `adc_vbat_read` / `adc_single_read` / watchdog start | 148 / 64 / 44 | 148 / 64 / 44 | Original C; board selection and optional battery result are in the glue. |
| `i2c_start` / `initI2S` / `adc_init` | 32 / 80 / 144 | 32 / 80 / 144 | Original C. |
| RTC binary time / date / set / trim / FAT timestamp | 44 / 44 / 36 / 48 / 70 | 44 / 44 / 36 / 48 / 70 | Original C. |
| `flash_erase_pages` / `boardDFUEnter` | 60 / 40 | 60 / 40 | Original C. New halfword program-and-verify is 148. |
| `chThdSleep` | 16 | 16 | Original C plus 16-byte checked thread wrapper. Bounded console write is 32 bytes. |
| Writable `config` / `SDU1` / audio DMA / shared workspace / idle area | 116 / 320 / 384 / 4,096 / 176 | 116 / 320 / 384 / 4,096 / 176 | RAM. The bring-up config seeds only the C-read fields. |

Application integration must give the C symbol `config` the address of the single `AppState.config` field, with its target size and offsets checked. The bring-up exports in the board and the T09a FatFs crate also need one owner for the six disk hooks when the real SD adapter is linked. The measurements above do not include a second config, a second filesystem or the application SD protocol.

## Controlled comparisons

Each row changes one selection on the same retained-C boot code at `8733eb0433011f95456bcaf6644cb21969a1a48f`. Every row uses a 1,792-byte PSP, 640-byte MSP and 16-byte F072 DFU reservation. Later boundary fixes add 96 bytes to the default boot image and 84 to the blocking boot image. Deltas from different rows cannot be added to predict an integrated link.

| F072 boot selection | Flash | Change from reference | Static SRAM |
|---|---:|---:|---:|
| Rust 1.99.1, GNU arithmetic, retained C flags | 24,404 | 0 | 5,792 |
| Whole image uses Rust compiler-builtins arithmetic | 23,588 | −816 | 5,792 |
| Retained C compiled with `-Os` | 23,884 | −520 | 5,792 |
| `nightly-2026-12-07`, rebuilt core, immediate-abort, source locations off | 24,256 | −148 | 5,792 |
| Same nightly with optional frame pointers on thumbv6m | 24,200 | −204 | 5,792 |
| Plain ChibiOS main, bounded write and audio wait | 22,988 | −1,416 | 5,648 |

The blocking loop services partial console input and output, sleeps through ChibiOS, and uses an IRQ-safe audio flag, bounded timer and masked WFI. Its boot smoke reached the first pulse. Its image has no task futures, scheduler or wakers. The 232-byte named entry remains in the combined entry/clock row above. Full sweep, command dispatch, media and display service latencies require integration.

At `f58d57c` a separate two-ready-bit executor uses 24,216 flash and 5,792 static bytes. Against the matching default it saves 284 flash and 8 static bytes. Both futures run in the smoke, occupy 72 and 4 PSP bytes, and exchange the 1 ms pulse. Per-task IRQ-ready bits, deadlines, device interest and masked WFI retain substantially more code than the blocking entry. The experiment patch against this commit is in the measurement cache at `levers/minimal/two-ready-bits.patch`, SHA-256 `e9870048374f9bd0a10e0447fd9800fe5bff1a1e3b8287c3d484eb353689e8c7`.

The earlier pure-Rust comparison links the two-task runtime, `usb-device`/`stm32-usbd`, F072 FatFs with a disconnected media adapter, and compiler-builtins. It measured 19,496 flash and 5,388 static bytes. The binary SHA-256 is `e75438769ec77e9f30b1bc640e0aaafbbefe82518286ce1d69d90223358f9a89`. The retained-C decision stopped the pure-Rust stack matrix after this row. There is no measured Embassy USB or Embassy executor pair with equivalent device behavior. Retaining `usbcfg.c` preserves the original descriptors and class behavior in software. Physical enumeration and the replacement board's complete wire behavior remain unverified.

### Scalar arithmetic and the audio deadline

The F072 instruction replay of 17 scalar EABI operations returned the same bits from the pinned C, GNU-backed and builtins-backed images for all tested operands (110–201 comparisons per operation, finite floating inputs). GNU/builtins stack depths were 32/56 bytes for add, 40/56 for subtract, and 32/100 for multiply and divide. The deepest observed helper, unsigned 64-bit division with remainder, used 72/160 bytes. These figures exclude its caller and exception entry.

The T04 `b5200e2352631b6e4e787caea8da421f232b86d0` replay covered 264 blocks of 48 pairs. Every accumulator matched the C oracle. C/GNU-Rust/builtins-Rust worst instruction counts were 2,724/2,810/2,939. Worst per-input ratios were 1.054 and 1.096 against the 1.10 ceiling. The 48 MHz instruction/flash timing model puts the bounds at 127.5/136.4/144.6 µs against 150 µs. Observed DSP stack depths were 80/72/96 bytes, including an 8-byte wrapper on the Rust paths. The 816-byte saving costs 8.2 µs of modeled audio margin and 24 DSP stack bytes. Physical IRQ latency, interference and DMA overruns still require the instrument.

### Nightly and application code

`nightly-2026-12-07` is rustc `1.102.0-nightly (d25cb0721 2026-12-06)`. The T05b direct-call probe at `b6e9a4a0876916e8f11d4663a99e588207a580e7` gives stable/nightly linked text of 48/48 bytes for the empty probe, 1,514/1,500 for storage, 6,326/5,372 for calibration, and 7,788/6,824 combined. The combined saving is 964 bytes on that module fixture. The 148-byte nightly gain on the boot image and 56 additional bytes from frame-pointer omission are separate measurements. The nightly toolchain remains an experiment.

## Full-port budgets

The following are planning ceilings for the integrated H image. Replace them with linked bytes as the application enters the image. The fixed-code cap below is already exceeded by the R3 boundary.

| Flash allocation | Bytes | Main SRAM allocation | Bytes |
|---|---:|---|---:|
| Retained C, arithmetic, board glue, bus and execution | 24,000 | Measured fixed static including workspace, audio DMA, config, idle thread | 5,872 |
| UI, fonts and icons | 23,500 | PSP including both task futures on R3 | 1,792 |
| Plot and display application | 17,000 | MSP including nested interrupt frames | 640 |
| Sweep, commands and console | 16,500 | DFU sentinel window | 16 |
| Math, DSP, storage and calibration code | 11,500 | Properties including calibration | 4,252 |
| Device and SD protocols, file operations | 4,804 | Complex measurement arrays | 1,616 |
| Integration margin | 1,000 | Remaining application data, including plot indices | 2,068 |
| | | Minimum free headroom | 128 |
| **F072 capacity** | **98,304** | **F072 capacity** | **16,384** |

The C plot indices alone use 2,020 bytes. That leaves only 48 of the 2,068 application bytes for other state if every reservation holds. Integrating the complete application state, plot buffers and command paths can force a budget change. The final E6 flash ceiling is 97,304 bytes to leave 1,000 unused.

## E5 stack evidence

The full fixed probe's 5,872 static bytes include 4,096 shared workspace, 384 audio DMA and 176 ChibiOS idle working area. The other 1,216 include drivers, queues, configuration, 32-byte TX/RX SPI staging and alignment. The two R3 futures use 72 and 20 bytes allocated on PSP. The separately measured blocking variant has zero task futures. F072 reserves 16 bytes at `0x20003ff0`. F303 reserves four at `0x20009ffc`, has a 312-byte idle area, and its default image occupies 24,812 flash and 6,104 static bytes. Saved data starts at `0x08018000` and `0x08023800` respectively.

The F072 fixture boots the actual ELF and runs the linked FatFs on a synthetic writable FAT12 volume. Sector callbacks use scripted storage. It measures the lowest SP with the board entry already on PSP. The second fixture invokes the linked audio handler, supplies a nested exception frame, then runs the retained TIM2 and USART1 handlers. The C vector setup gives both priority 2 over priority-3 audio. The F072 ADC and USB share priority 3 with audio.

| F072 path | Observed stack bytes |
|---|---:|
| PSP, open / write / sync / seek / read / close | 392 / 368 / 280 / 272 / 320 / 280 |
| PSP, mount / open directory / read directory / close directory / unlink | 336 / 312 / 280 / 248 / 440 |
| PSP largest observed plus up to 36 bytes for exception entry | 476 of 1,792 |
| MSP, audio only | 244 |
| MSP, audio with nested TIM2 / USART1 | 320 / 328 of 640 |

Both stacks have verified link reservations and a painted bottom-word check. The check detects corruption on a subsequent pass. It cannot bound a faulting path. The main high-water measurement lacks final application call chains, real SD protocol and USB traffic. The audio fixture uses the bring-up sink. The T04 DSP result above is a separate call path. E5 acceptance still needs the integrated callbacks, command and long FatFs paths and physical high-water data.

Running the same FatFs fixture on the blocking entry gives PSP open/write/read/unlink depths of 208/184/136/256 bytes. Its maximum including an initial exception frame is 292 bytes. Both variants observe the same 328-byte nested MSP maximum. The full-method link roots in this comparison keep the disk functions distinct for instrumentation. A separate blocking-loop test scripts a zero-byte CDC write followed by recovery. It observes the same source byte on the retry, then the second byte, two bounded writes accepted in order, and interrupts enabled at each queue call. Physical USB behavior and a command nested inside a modal wait are outstanding.

## Reproduction

Use stable `1.99.1`, bundled ChibiOS (SHA-256 `11eb00d15bc69f29e3f17f1053dc4bb5801ab031656f3e614a07e3d2d0dc21cb`) and GNU Arm Embedded 8-2018-q4, GCC 8.2.1. Point `BOOT_PYTHON` to a Python environment with Unicorn 2. The workspace script uses Cargo's pinned targets and an SSD cache. The commands below start in the repository root.

```bash
export CARGO_TARGET_DIR="$HOME/.cache/build/nanovna-rust-port/rp-t01"
export BOOT_PYTHON="$HOME/.cache/nanovna-rust-feasibility/link-probe/venv/bin/python"
rust/run check
rust/run negative
rust/run boot
rust/run stack
rust/run plain
"$BOOT_PYTHON" -B rust/checks/boot.py --plain "$CARGO_TARGET_DIR/plain-retained/thumbv6m-none-eabi/release/nanovna-h"
CARGO_TARGET_DIR="$CARGO_TARGET_DIR/dwarf" CARGO_PROFILE_RELEASE_DEBUG=line-tables-only rust/run e1
```

For the blocking stack comparison, build `nanovna-h` from `rust/` with `--locked --release --target thumbv6m-none-eabi --features blocking-boot,size-probe` in a separate target directory. Pass that linked ELF to `"$BOOT_PYTHON" -B checks/stack.py`.

`rust/checks/size-report ELF ARM_BIN --map MAP --glue --functions --module NAME` reports linked symbols and read-only data with a matching module name. It excludes arithmetic from those subtotals and checks map addresses against the ELF. `--probe-lines` needs release debug information. `--baseline-map H.map --c-object hardware.o` gives the C linked input (2,158 bytes). `--baseline-elf H.elf --c-symbol adc_vbat_read` gives the C symbol (148 bytes). Anonymous constants and inlined code in a different module's symbols require separate attribution. ABI aliases sharing an address consume bytes once.

For ARM arithmetic, run `rust/checks/arithmetic.py` with the three ELFs in C, default, builtins order using the same Unicorn environment. Build the alternate board with `VNA_ARITHMETIC=builtins` or `VNA_C_SIZE=1` under separate target directories. To reproduce the nightly comparison use `cargo +nightly-2026-12-07 build --locked --release -Zbuild-std=core --target thumbv6m-none-eabi -p nanovna-h` from `rust/`. Set `RUSTFLAGS` to `-C linker=$PWD/backend/retained-lld -C linker-flavor=ld.lld -C opt-level=z -C panic=immediate-abort -Zunstable-options -Zlocation-detail=none` with the linker path expanded by the shell. For the frame-pointer variant, export the exact nightly target with `rustc +nightly-2026-12-07 -Zunstable-options --target thumbv6m-none-eabi --print target-spec-json`, set `frame-pointer` to `may-omit`, retain the JSON basename `thumbv6m-none-eabi.json` and pass its full path with `-Zjson-target-spec`.
