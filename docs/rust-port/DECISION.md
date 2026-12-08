# Rust port: architecture decision memo

Status: revision 4, 2026-12-08, by the campaign lead (Cairn campaign `nanovna-rust-port`).
Revision 1 (`76efd81c`) was rejected by independent review R01 (Gemini 4 Neon). Revision 2 (`8251a1e`) was approved with required changes by review R02; revision 3 (`0371d49`) applied them and was approved by R03. Revision 4 replaces the cooperative executor with one thread and blocking calls, after the first size measurements and boundary review RV-A. Section 9 lists what changed in each revision.

Baseline C source: `master@cb6427c9c20002ebe26efd55808e50daee837bce` (firmware 1.2.50 plus the four landed C fixes). Measured figures come from [BASELINE.md](BASELINE.md) at that commit. The feasibility study used `72aabdc0`; its sizes are not used here.

## 1. Decision

Port the instrument to Rust above a low hardware boundary, and keep the existing C board support below it.

- **Portable Rust core.** All instrument behavior is `no_std`, allocation-free Rust: DSP, sweep, calibration, storage formats, console protocol, Touchstone and CAL files, plot, UI, measurement modules, number formatting.
- **Rust device drivers.** Si5351, TLV320AIC3204, LCD controllers, the SD card protocol and touch are Rust, written against bus-level traits (`vna-hal`), so they run in the host harness against device models.
- **Low hardware boundary.** I2C, SPI, GPIO, audio sample blocks, flash, CDC byte pipe, ADC, DAC, RTC, input edges, system control and time. Ledger decisions `T01-hal-v1` and `hal-flash-view` record the agreed interface.
- **One thread, blocking calls.** The instrument runs as one flow on the ChibiOS main thread, shaped like the C sweep thread: sweep, console commands, UI, drawing. There is no executor and no `async`. A call into `vna-hal` returns when the operation is done. The console is not a second flow; its input is handled at service points (below). The same code runs on the host, where blocking calls advance virtual time.
- **Retained C board support, both targets.** ChibiOS kernel and the HAL parts in use (USB low-level driver, CDC serial, the USART1 serial console, queues), `board.c`, the register-level drivers (I2C, I2S, ADC, DAC, RTC with its backup registers, EXTI, flash, GPIO, DMA), `hardware.c`, `usbcfg.c`, FatFs and the libgcc runtime.
- **No edits to existing C files.** New C glue, linker scripts with storage assertions and build logic live under `rust/`.

### The seam between retained C and Rust

Retained C calls Rust through these symbols, and no others:

| Symbol | Caller | Rule |
|---|---|---|
| One entry function | C `main()` after board init | Runs the instrument loop; never returns |
| `i2s_lld_serve_rx_interrupt` | Audio DMA interrupt | Lock-free; hands one half-buffer to the DSP accumulators |
| `handle_button_interrupt` | EXTI interrupt | Records an input edge |
| `handle_touch_interrupt` | ADC watchdog interrupt | Records the event and masks the watchdog until the instrument loop has served it |
| `disk_initialize`, `disk_status`, `disk_read`, `disk_write`, `disk_ioctl`, `get_fattime` | FatFs | Synchronous; they use the same blocking SPI path as the display. No display transfer is in flight when a hook runs |
| `config` (data) | `usbcfg.c` reads `_vna_mode`; the ADC drivers read `_vbat_offset` | Rust exports the object with the C layout of `config_t` |

Rules for the glue:

- Rust runs on the ChibiOS main thread and may use the blocking forms of the retained kernel and drivers, as the C application does: a thread sleep for a delay, a blocking write for console output. Console input is read only in the non-blocking form (`TIME_IMMEDIATE`).
- The wait for audio blocks is a loop that checks a counter the interrupt updates and then waits for an interrupt, as C does (`DSP_WAIT`). Nothing needs a waker, and no interrupt handler calls into a scheduler.
- A flag or counter shared with an interrupt is one machine word read and written whole, or it is guarded by the ChibiOS lock calls that save and restore the interrupt state. Rust does not hold its own interrupt mask across a ChibiOS call: on ARMv6-M the ChibiOS unlock enables interrupts unconditionally (RV-A, M2).
- The instrument loop runs on the ChibiOS main stack. The build under `rust/` raises `USE_PROCESS_STACKSIZE` and does not create the C sweep thread; E5 sets the size.
- The display and the SD card share SPI1 and its DMA channels. The SPI driver sits inside `lcd.c` today, so it becomes new code under `rust/`. It has one blocking path for both users. The display may start the transfer of one cell, render the next cell into the other half of the workspace, and then wait for the transfer, as `lcd.c` does; that is a start call and a finish call, and no transfer is in flight when the display code returns. The shared workspace owner must hold the bus before either user runs.

### The console without a second thread

C runs the console in the main thread and the instrument in a sweep thread. The console thread parses a line and then does one of three things (`main.c:3470-3500`): it answers `err: busy` at once, it runs the command itself, or it hands the command to the sweep thread, which runs it in its loop step (`main.c:288-303`). Rust keeps the three outcomes and the same flag tests in one thread:

- A **service point** reads the input queue without blocking into the line buffer and echoes. On a complete line it applies the C dispatch rule: busy is answered there; a command that C runs in the console thread runs there; a command that C hands to the sweep thread is stored and runs in the loop step.
- The service points are the loop step and the one wait function that every delay and the audio wait in the core go through. No other code reads console input, and no command runs while a frame is drawn or a filesystem call is in progress.
- The wait function takes the application state by exclusive reference, so the compiler makes every caller treat the state as changed after a wait. The state has one owner and needs no lock or shared cell.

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
5. **Two preemptive threads as in C.** Keeps C's immediate console response in every state, but the console thread and the sweep thread then share the application state at arbitrary instructions. C tolerates those races; Rust would need locks or atomics around the state, and the harness could not control the interleavings. One thread with service points keeps the C dispatch rule without sharing.
6. **Mechanical C-to-Rust translation.** Unsafe, untestable, keeps the ownership problems.
7. **Rust filesystem.** No mature `no_std` writable exFAT with long filenames.
8. **One cooperative executor with two `async` tasks (revisions 1 to 3).** Withdrawn on measurement; the figures are author reports on unreviewed candidates, thumbv6m, release profile:

   | Code | C | Rust with `async` | Rust without |
   |---|---|---|---|
   | Display driver, text and primitives (`lcd.c` part) | about 2,340 B | 7,738 B (`6e6205e`); each `async` method is 50 to 850 B larger than without | 3,684 B (`3e42c24`): driver 1,434 B, text and primitives 2,250 B |
   | Si5351 and codec drivers | 2,290 B | 3,130 B (`629af28`); the tune path is 1,208 B against 736 B | 2,408 B (`a9d09f3`); the tune path is 912 B |
   | Console and formatter | about 9 KiB and 1,880 B | 25,976 B, and a 2,936 B task future in RAM (`f4fd04b`) | not measured |
   | Math and DSP (no `async` in either) | 2,560 B | | 2,514 B (`b5200e2`) |
   | Application state (no `async` in either) | 2,218 B | | 2,278 B (`610ea19`) |
   | Fixed cost F before the board methods | | 24,332 B against the 24,000 B gate | not yet measured (T01) |

   An `async` display makes every function that draws a state machine, and that is most of the UI (22.6 KiB in C, already built for size). Review RV-A also found faults that belong to the executor and not to the boundary: the retained interrupt handlers cannot wake a task, and three scheduler mutants that lose wakeups pass the tests (M1); time is frozen inside one poll, so a time-bounded loop in a FatFs hook never ends on the host (H3); the cell overlap cannot be expressed under the borrowing rules (H4). One thread removes all three by construction.

## 4. Known behavior differences: the console

Console input is seen only at service points. Between two service points there is a window in which C's console thread would have preempted the sweep thread. The windows are the stretches without a wait: the arithmetic of one sweep point, one frame redraw, and one FatFs call. A card fault can hold a FatFs call for up to about one second.

- **Latency.** Echo, busy replies and the commands that C runs in the console thread are immediate in C. In Rust they happen at the next service point.
- **USB.** The retained stack keeps answering at interrupt level. When its 64-byte receive buffer is full the device stops accepting data and the host waits; nothing is dropped.
- **Serial console (USART1).** The receive queue holds 64 bytes, which is one full command line, and there is no flow control. Bytes beyond that which arrive inside one window are dropped. In C the console thread drains the queue at once.
- **Filesystem calls.** A command that arrives during a FatFs call is dispatched after the call returns, against the state at that time. In C it is dispatched during the call and gets `err: busy`.
- **Modal UI waits** go through the wait function, so the busy reply comes within one wait step, in the same states as in C.
- **Reply output.** A reply is written with blocking writes, as in C. In C a host that stops reading stalls only the thread that runs the command, which is the sweep thread for most commands. In Rust it stalls the instrument until the host reads or disconnects.

`COMPAT.md` classifies these windows and the verification contract tests them.

## 5. Numerics

- C is built with `-ffast-math -fsingle-precision-constant` on both targets. GCC may reassociate and replace divisions. Bit-exactness against C is therefore not the general rule for float chains on either target.
- Exact where exactness is derivable: per-block integer sums on both targets (C's signed `/16` rounds toward zero); the F072 float accumulators, which C updates inside the audio interrupt with one conversion and one add per block (Rust mirrors this); F303 integer accumulators; checksums; storage bytes; accept and reject decisions.
- Float chains (gamma, calibration, interpolation, FFT) on both targets are judged against an independent higher-precision reference with a derived bound. The verification owner sets the bound before seeing Rust results and states C's own error against the same reference.
- Expected outputs come from C execution, captures or independent oracles. They are never regenerated from Rust.
- The existing host tests build selected F072 files with per-test stubs. Nothing builds the F303 configuration on the host today. The reference oracle (T02) states its real scope per subject.
- `VERIFICATION.md` (T02) holds the bounds, including near-zero references and the noise floor, the negative control for each critical check, and the audit of the study's gamma probe (`test_arm.py` asserts no bound and normalizes differently from the report).

## 6. Simulation

- **Host instrument simulator** (`vna-sim`). Production Rust runs unchanged above `vna-hal` against models: synthesizer and codec feeding sample blocks from a device-under-test model, display framebuffer, SD block device with FAT and exFAT images, flash, CDC and UART pipes, buttons and touch, and virtual time. Blocking calls advance virtual time and run the device models, so a run is one deterministic sequence: there is no scheduler and no interleaving to choose. It covers sweeps, calibration, console sessions with input arriving at chosen virtual times, UI flows, file export and import, and fault injection. It does not model RF accuracy, USB enumeration or real interrupt timing.
- **Target-function execution** under Unicorn for both ABIs: numerics and code generation of selected functions, exact comparison with the C images, stack depth and instruction counts.
- **Not simulated:** the retained C board support. Its evidence is unchanged source with field history, the link-time assertions, and hardware checks.
- **Whole-MCU emulation** (E4) only if a named scenario needs it. No emulator is installed on the build host.

## 7. Budgets and experiments

F072 flash, bytes, from the C map: retained C is 22,495 (startup 800, kernel 1,429, HAL with the serial console 2,332, USB 3,926, FatFs 5,918, libgcc 5,828, newlib 104, `hardware.o` 2,158). The C being replaced is 73,873, including the SPI and DMA driver inside `lcd.o`, which moves into the fixed part. Linker fill is 36. The window is 98,304, so the whole port has 1,900 B more than C uses today. Rust must be about as dense as C.

| ID | Question | Gate |
|---|---|---|
| E1 | F072 fixed cost F: retained C, FFI glue, SPI and DMA driver. Also: one arithmetic runtime only (no second float or division runtime; the `mem*` routines come from newlib as in C) | F ≤ 24,000 B. Above that, reopen. First result under revision 3: 24,332 B before the board methods. |
| E5 | F072 RAM: one main stack (C has 1,024 B for the sweep thread and 640 B for main), worst call depth (a modal UI wait that runs a console command; FatFs under a UI or console command; nested interrupts), the idle thread area, overflow strategy, DFU magic slot kept clear | Static data and measured worst stack ≤ 16,384 B with ≥ 128 B margin. |
| E7 | Is `async` the size cost? Synchronous variants of the Si5351 and codec drivers and of the display driver, with the same arithmetic, tables and tests | Done (section 3, item 8). Without `async` the synthesizer and codec drivers shrink by 23% to 1.05 times C, and the display code by 52%. The display driver itself is then smaller than its C; the display text and primitives are still about three times their C (2,250 B against about 750 B) for reasons that are not `async`, and need a density pass. |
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

Changes from revision 3:

| Revision 3 | Finding | Revision 4 |
|---|---|---|
| One cooperative executor, two `async` tasks | Code with `async` measured at 1.4 to 3.3 times the C it replaces on thumbv6m, against 1,900 B of headroom; the same drivers without it are at 1.05 times C or below (section 3, item 8) | One thread, blocking calls |
| Glue uses only non-blocking forms; the executor polls readiness | The retained handlers cannot wake tasks; lost wakeups were untested (RV-A M1) | Blocking forms on the main thread; no wakers |
| Blocking SPI path beside the asynchronous display path | Two paths on one bus, and the cell overlap could not be expressed (RV-A H3, H4) | One blocking path; start and finish calls for the cell overlap |
| The console is a task | A task future of 2,936 B, and the console could not answer during modal waits without sharing state | Service points with the C dispatch rule; the state has one owner |
| Section 4 covered filesystem calls only | One thread adds latency windows | Section 4 lists every console difference |
| E1 "libgcc supplies every `__aeabi_*`" | The `mem*` aliases come from newlib in C too | One arithmetic runtime (ledger `e1-arithmetic-rule`) |
