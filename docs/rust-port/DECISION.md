# Rust port: architecture decision memo

Status: revision 3, 2026-12-08, by the campaign lead (Cairn campaign `nanovna-rust-port`).
Revision 1 (`76efd81c`) was rejected by independent review R01 (Gemini 4 Neon). Revision 2 (`8251a1e`) was approved with required changes by review R02; revision 3 applies them. The lead checked the reviewer's facts in source. Section 9 lists what changed.

Baseline C source: `master@cb6427c9c20002ebe26efd55808e50daee837bce` (firmware 1.2.50 plus the four landed C fixes). Measured figures come from [BASELINE.md](BASELINE.md) at that commit. The feasibility study used `72aabdc0`; its sizes are not used here.

## 1. Decision

Port the instrument to Rust above a low hardware boundary, and keep the existing C board support below it.

- **Portable Rust core.** All instrument behavior is `no_std`, allocation-free Rust: DSP, sweep, calibration, storage formats, console protocol, Touchstone and CAL files, plot, UI, measurement modules, number formatting.
- **Rust device drivers.** Si5351, TLV320AIC3204, LCD controllers, the SD card protocol and touch are Rust, written against bus-level traits (`vna-hal`), so they run in the host harness against device models.
- **Low hardware boundary.** I2C, SPI, GPIO, audio sample blocks, flash, CDC byte pipe, ADC, DAC, RTC, input edges, system control and time. Ledger decisions `T01-hal-v1` and `hal-flash-view` record the agreed interface.
- **One cooperative executor.** The sweep/UI flow and the console are two `async` tasks in one context. The same task code and scheduler run on the host under virtual time, so interleavings are controlled at await points.
- **Retained C board support, both targets.** ChibiOS kernel and the HAL parts in use (USB low-level driver, CDC serial, the USART1 serial console, queues), `board.c`, the register-level drivers (I2C, I2S, ADC, DAC, RTC with its backup registers, EXTI, flash, GPIO, DMA), `hardware.c`, `usbcfg.c`, FatFs and the libgcc runtime.
- **No edits to existing C files.** New C glue, linker scripts with storage assertions and build logic live under `rust/`.

### The seam between retained C and Rust

Retained C calls Rust through these symbols, and no others:

| Symbol | Caller | Rule |
|---|---|---|
| One entry function | C `main()` after board init | Runs the executor; never returns |
| `i2s_lld_serve_rx_interrupt` | Audio DMA interrupt | Lock-free; hands one half-buffer to the DSP accumulators |
| `handle_button_interrupt` | EXTI interrupt | Records an input edge |
| `handle_touch_interrupt` | ADC watchdog interrupt | Records the event and masks the watchdog until the executor has served it |
| `disk_initialize`, `disk_status`, `disk_read`, `disk_write`, `disk_ioctl`, `get_fattime` | FatFs | Synchronous; use a blocking SPI path after the display DMA transfer has finished |
| `config` (data) | `usbcfg.c` reads `_vna_mode`; the ADC drivers read `_vbat_offset` | Rust exports the object with the C layout of `config_t` |

Rules for the glue:

- Rust calls the retained queues and drivers only in their non-blocking forms (`TIME_IMMEDIATE`). The ChibiOS defaults block forever and would park both tasks.
- The retained interrupt handlers do not know Rust wakers. When no task is ready, the executor masks interrupts, checks readiness (input queues, timers, interrupt flags), then waits for an interrupt.
- The executor runs on the ChibiOS main stack. The build under `rust/` raises `USE_PROCESS_STACKSIZE` and does not create the C sweep thread; E5 sets the size.
- The display and the SD card share SPI1 and its DMA channels. The SPI driver sits inside `lcd.c` today, so it becomes new code under `rust/`. FatFs hooks cannot await, so the driver has a blocking path beside the asynchronous display path, and the shared workspace owner must hold the bus before either runs.

## 2. Why the board support stays in C

| Fact | Consequence |
|---|---|
| No NanoVNA-H4 exists on the bench. The bench has no scope or logic analyzer. No Rust image may be flashed yet. | New register-level code for F303 could not be validated at all. Retained C has field history; the new unverified surface shrinks to the FFI shim. |
| F072 flash headroom is 1,900 B (image 96,404 B of 98,304 B). | The kernel is only 1,429 B, so removing ChibiOS frees little. C USB is 3,926 B and exact; Rust USB stacks are larger and emit different descriptors. |
| `usbcfg.c` fixes the USB identity (VID 0483, PID 5740, no IAD, serial from the device ID). F072 and F303 use different USB packet memory layouts and pull-up methods. | Retaining it keeps host-tool compatibility on both targets without new work. |
| Both I2S drivers set the long-frame-sync bit beside a "short sync" comment. | With no instrument to capture the frame, the proven register setting is kept unchanged. This is recorded as unresolved, not explained. |
| On F072 `board.c` checks the DFU magic word (`0x20003FF0`) and the lever before RAM init. On F303 `boardDFUEnter()` jumps straight to system memory and nothing is checked at boot. | Both behaviors are kept as they are, without re-deriving stack and memory placement. Rust must quiesce DMA and peripherals before it requests DFU on F303. |
| FatFs on F072 needs `strchr`, integer division helpers and `mem*`. | The C link already provides them. |
| libgcc float uses 32 B of stack per call and is the routine C already runs in the audio interrupt. R01 measured the Rust default routines at 64 to 108 B and a slower add. | Interrupt cost and stack depth stay comparable to C. |

The Rust-owned share remains the application: 73,873 of the 96,404 bytes of the F072 image (77%).

## 3. Rejected and deferred alternatives

1. **Pure-Rust board crates (revision 1 of this memo).** Better type-level ownership and no ChibiOS. Deferred, not built in this campaign. Reopen for one target only when that target has a board, a flashing authorization and instruments for I2S and timing, and when E1 and E5 show margin.
2. **Incremental replacement inside the C application (the study's sequence).** Each step adds FFI across application data structures and leaves the C architecture's ownership problems in place. The chosen split puts the single FFI seam at the hardware boundary instead.
3. **Full `embassy-stm32` HAL.** Released 0.6.0 omits F303 I2S, and `stm32-metapac` 21.0.0 lacks the F303 I2S registers.
4. **RTIC.** RTIC runs priority tasks on one shared stack, so RAM is not the objection (revision 1 was wrong). It is not chosen because preemptive tasks make host scheduling non-deterministic and the retained ChibiOS interrupt setup already covers the hard-real-time parts.
5. **Two preemptive threads as in C.** Keeps C's immediate busy replies during filesystem calls but gives up deterministic interleaving in the harness and brings back shared-state locking.
6. **Mechanical C-to-Rust translation.** Unsafe, untestable, keeps the ownership problems.
7. **Rust filesystem.** No mature `no_std` writable exFAT with long filenames.

## 4. Known behavior differences: filesystem calls

FatFs is synchronous. While one FatFs call runs, neither task runs. A card fault can hold a call for up to about one second.

- **USB.** The retained stack keeps answering at interrupt level. When its 64-byte receive buffer is full the device stops accepting data and the host waits; nothing is dropped. A command that arrives in the window is served after the call returns. In C it gets an immediate busy reply.
- **Serial console (USART1).** The receive queue holds 64 bytes, which is one full command line, and there is no flow control. Bytes beyond that which arrive during one FatFs call are dropped. In C the console thread drains the queue and answers busy.
- **Modal UI waits** are not FatFs calls: the busy reply is immediate, as in C.

`COMPAT.md` classifies these windows and the verification contract tests them.

## 5. Numerics

- C is built with `-ffast-math -fsingle-precision-constant` on both targets. GCC may reassociate and replace divisions. Bit-exactness against C is therefore not the general rule for float chains on either target.
- Exact where exactness is derivable: per-block integer sums on both targets (C's signed `/16` rounds toward zero); the F072 float accumulators, which C updates inside the audio interrupt with one conversion and one add per block (Rust mirrors this); F303 integer accumulators; checksums; storage bytes; accept and reject decisions.
- Float chains (gamma, calibration, interpolation, FFT) on both targets are judged against an independent higher-precision reference with a derived bound. The verification owner sets the bound before seeing Rust results and states C's own error against the same reference.
- Expected outputs come from C execution, captures or independent oracles. They are never regenerated from Rust.
- The existing host tests build selected F072 files with per-test stubs. Nothing builds the F303 configuration on the host today. The reference oracle (T02) states its real scope per subject.
- `VERIFICATION.md` (T02) holds the bounds, including near-zero references and the noise floor, the negative control for each critical check, and the audit of the study's gamma probe (`test_arm.py` asserts no bound and normalizes differently from the report).

## 6. Simulation

- **Host instrument simulator** (`vna-sim`). Production Rust runs unchanged above `vna-hal` against models: synthesizer and codec feeding sample blocks from a device-under-test model, display framebuffer, SD block device with FAT and exFAT images, flash, CDC and UART pipes, buttons and touch, and virtual time. It covers sweeps, calibration, console sessions, UI flows, file export and import, fault injection and task interleavings. It does not model RF accuracy, USB enumeration or real interrupt timing.
- **Target-function execution** under Unicorn for both ABIs: numerics and code generation of selected functions, exact comparison with the C images, stack depth and instruction counts.
- **Not simulated:** the retained C board support. Its evidence is unchanged source with field history, the link-time assertions, and hardware checks.
- **Whole-MCU emulation** (E4) only if a named scenario needs it. No emulator is installed on the build host.

## 7. Budgets and experiments

F072 flash, bytes, from the C map: retained C is 22,495 (startup 800, kernel 1,429, HAL with the serial console 2,332, USB 3,926, FatFs 5,918, libgcc 5,828, newlib 104, `hardware.o` 2,158). The C being replaced is 73,873, including the SPI and DMA driver inside `lcd.o`, which moves into the fixed part. Linker fill is 36. The window is 98,304, so the whole port has 1,900 B more than C uses today. Rust must be about as dense as C.

| ID | Question | Gate |
|---|---|---|
| E1 | F072 fixed cost F: retained C, FFI glue, executor, SPI and DMA driver. Also: libgcc supplies every `__aeabi_*` routine and no second float runtime is linked | F ≤ 24,000 B. Above that, reopen. |
| E5 | F072 RAM: size of the two task futures, main stack size, worst call depth with FatFs and nested interrupts, the idle thread area, overflow strategy, DFU magic slot kept clear | Static data, futures and measured worst stack ≤ 16,384 B with ≥ 128 B margin. |
| E6 | Whole-image projection, first when at least 8 KiB of C code has a linked Rust replacement in the F072 image, then at every integration. Code and constant data are counted separately. `projected = F + ported Rust + unported C code × measured code ratio + unported C constant data` | projected ≤ 97,304 B (1,000 B reserve). Above: first the stable levers (no `core::fmt`, fewer generic instances, no duplicate runtime), then the standard library built with immediate-abort panics on a pinned nightly, then escalate to the owner with options (named modules stay in C on F072, or a scope decision). |
| E2 | Audio interrupt path on thumbv6m including the float adds: exact accumulators, instruction count against 250 µs at 48 MHz | Within 10% of C's instruction count; above that, tune (per-crate optimization level, hand tuning) before acceptance. Hard limit: worst case ≤ 150 µs. |
| E4 | Whole-MCU emulation | See section 6. |

E3 (register-level F303 I2S in Rust) is withdrawn with the pure-Rust board crates.

## 8. Process

- **Review rule.** A reviewer must be a different underlying model from every model that authored the scope. Approval is bound to a commit and a path scope. Later semantic changes need renewed review. This covers firmware, tests and oracles, fixtures, simulator code, build logic, C glue, linker scripts, integration and conflict resolution, the design documents, and the lead's own edits. `INDEX.md` is a status record the lead keeps current on `master`; it is not a reviewed scope.
- **Review before landing.** From revision 2 on, a change is reviewed at a pinned commit on its worktree branch and lands with `git-land` only when its HEAD is fully covered by approvals. A branch awaiting review is not yet ready, so it does not conflict with the rule against leaving finished work unmerged. Commits that landed before this revision (workspace skeleton, boundary, baseline, inventory, first storage port) are reviewed where they are and fixed forward.
- **Interfaces.** Changes to `vna-hal` need the lead's agreement and a review before dependents build on them.
- **Toolchains.** Rust 1.99.1 stable pinned in `rust/rust-toolchain.toml`, `Cargo.lock` committed, `--locked`. GCC Arm Embedded 8-2018-q4 for all C. A nightly toolchain only through the E6 gate, pinned by date.
- **Hardware.** One NanoVNA-H (F072, serial 400). The owner's approval covers the C candidate window only. Every hardware check is BLOCKED until a Rust flashing approval exists; F303 hardware checks are BLOCKED until a board exists. Interrupt priorities stay as the retained C sets them. On F072 the audio DMA interrupt is at the lowest level, below the timer, UART and ADC interrupts; `vna-hal` and `ARCHITECTURE.md` must say this and not promise the highest priority. Worst-case service time, missed halves and stack high-water are hardware measurements for the handoff.
- **DMA placement.** F303 CCM RAM is CPU-only. DMA buffers (audio, display/SD workspace) stay in main RAM; the linker script asserts it.

## 9. Changes from revision 1

| Revision 1 | Finding | Revision 2 |
|---|---|---|
| Pure-Rust board crates, async on one stack | No H4 board, no instruments, 1,900 B flash headroom, USB and I2S risks | Retained C board support under the same boundary |
| F072 headroom 3,632 B flash, 184 B RAM | Stale: those were `72aabdc0` | 1,900 B and 176 B at the baseline |
| "One stack replaces three" | The shell thread is disabled in the build | Removed; RAM is budgeted by E5 |
| "Dropping ChibiOS frees flash" | The kernel is 1,429 B | Removed |
| Audio interrupt is integer-only as in C | F072 accumulates in float in the interrupt | Mirror C per target |
| F072 float bit-exact to C | C uses `-ffast-math` | Derived bound on both targets, exact where derivable |
| RTIC needs thread stacks | False | Corrected reason |
| Trunk first, review after landing | Conflicts with "integrate reviewed work" | Review before landing |
| No gates on experiments | | Gates in section 7 |

Changes from revision 2 (review R02): the full list of symbols at the C seam and the glue rules; the serial console caveat; the F303 DFU fact; the simulation section restored; E6 changed from per-object ratios to a whole-image projection; E1 budget and reserve arithmetic corrected; pointers to the verification policy.
