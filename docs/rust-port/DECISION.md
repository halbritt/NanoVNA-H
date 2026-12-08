# Rust port: architecture decision memo

Status: revision 2, 2026-12-08, by the campaign lead (Cairn campaign `nanovna-rust-port`).
Revision 1 (`76efd81c`) was rejected by independent review R01 (Gemini 4 Neon). The lead checked the reviewer's main facts in source and accepted them. Section 8 lists what changed.

Baseline C source: `master@cb6427c9c20002ebe26efd55808e50daee837bce` (firmware 1.2.50 plus the four landed C fixes). Measured figures come from [BASELINE.md](BASELINE.md) at that commit. The feasibility study used `72aabdc0`; its sizes are not used here.

## 1. Decision

Port the instrument to Rust above a low hardware boundary, and keep the existing C board support below it.

- **Portable Rust core.** All instrument behavior is `no_std`, allocation-free Rust: DSP, sweep, calibration, storage formats, console protocol, Touchstone and CAL files, plot, UI, measurement modules, number formatting.
- **Rust device drivers.** Si5351, TLV320AIC3204, LCD controllers, the SD card protocol and touch are Rust, written against bus-level traits (`vna-hal`), so they run in the host harness against device models.
- **Low hardware boundary.** I2C, SPI, GPIO, audio sample blocks, flash, CDC byte pipe, ADC, DAC, RTC, input edges, system control and time. Ledger decisions `T01-hal-v1` and `hal-flash-view` record the agreed interface.
- **One cooperative executor.** The sweep/UI flow and the console are two `async` tasks in one context. The same task code and scheduler run on the host under virtual time, so interleavings are controlled at await points.
- **Retained C board support, both targets.** ChibiOS kernel and the HAL parts in use (USB low-level driver, CDC serial, queues), `board.c` with its early DFU check, the register-level drivers (I2C, I2S, ADC, DAC, RTC, EXTI, flash, GPIO, DMA), `hardware.c`, `usbcfg.c`, FatFs and the libgcc runtime. Rust enters from C `main()` through one `extern "C"` function. The audio DMA interrupt calls one `extern "C"` Rust function.
- **No edits to existing C files.** New C glue, linker scripts with storage assertions and build logic live under `rust/`.

## 2. Why the board support stays in C

| Fact | Consequence |
|---|---|
| No NanoVNA-H4 exists on the bench. The bench has no scope or logic analyzer. No Rust image may be flashed yet. | New register-level code for F303 could not be validated at all. Retained C has field history; the new unverified surface shrinks to the FFI shim. |
| F072 flash headroom is 1,900 B (image 96,404 B of 98,304 B). | The kernel is only 1,429 B, so removing ChibiOS frees little. C USB is 3,926 B and exact; Rust USB stacks are larger and emit different descriptors. |
| `usbcfg.c` fixes the USB identity (VID 0483, PID 5740, no IAD, serial from the device ID). F072 and F303 use different USB packet memory layouts and pull-up methods. | Retaining it keeps host-tool compatibility on both targets without new work. |
| Both I2S drivers set the long-frame-sync bit beside a "short sync" comment. | With no instrument to capture the frame, the proven register setting is kept unchanged. This is recorded as unresolved, not explained. |
| `board.c` checks the DFU magic word (`0x20003FF0` H, `0x20009FFC` H4) and the lever before RAM init. | Recovery entry is preserved without re-deriving stack and memory placement. |
| FatFs on F072 needs `strchr`, integer division helpers and `mem*`. | The C link already provides them. |
| libgcc float uses 32 B of stack per call and is the routine C already runs in the audio interrupt. R01 measured the Rust default routines at 64 to 108 B and a slower add. | Interrupt cost and stack depth stay comparable to C. |

The Rust-owned share remains the application: about 73.9 KiB of the 96.4 KiB F072 image.

## 3. Rejected and deferred alternatives

1. **Pure-Rust board crates (revision 1 of this memo).** Better type-level ownership and no ChibiOS. Deferred, not built in this campaign. Reopen for one target only when that target has a board, a flashing authorization and instruments for I2S and timing, and when E1 and E5 show margin.
2. **Incremental replacement inside the C application (the study's sequence).** Each step adds FFI across application data structures and leaves the C architecture's ownership problems in place. The chosen split puts the single FFI seam at the hardware boundary instead.
3. **Full `embassy-stm32` HAL.** Released 0.6.0 omits F303 I2S, and `stm32-metapac` 21.0.0 lacks the F303 I2S registers.
4. **RTIC.** RTIC runs priority tasks on one shared stack, so RAM is not the objection (revision 1 was wrong). It is not chosen because preemptive tasks make host scheduling non-deterministic and the retained ChibiOS interrupt setup already covers the hard-real-time parts.
5. **Two preemptive threads as in C.** Keeps C's immediate busy replies during filesystem calls but gives up deterministic interleaving in the harness and brings back shared-state locking.
6. **Mechanical C-to-Rust translation.** Unsafe, untestable, keeps the ownership problems.
7. **Rust filesystem.** No mature `no_std` writable exFAT with long filenames.

## 4. Known behavior difference: filesystem calls

FatFs is synchronous. While one FatFs call runs, neither task runs. USB stays serviced at interrupt level by the retained stack and its queues, so no input is lost. A console command that arrives in that window is served after the call returns. In C it gets an immediate busy reply. During modal UI waits the busy reply is immediate, as in C. The compatibility classification (`COMPAT.md`) and the verification contract cover this window explicitly.

## 5. Numerics

- C is built with `-ffast-math -fsingle-precision-constant` on both targets. GCC may reassociate and replace divisions. Bit-exactness against C is therefore not the general rule for float chains on either target.
- Exact where exactness is derivable: per-block integer sums on both targets (C's signed `/16` rounds toward zero); the F072 float accumulators, which C updates inside the audio interrupt with one conversion and one add per block (Rust mirrors this); F303 integer accumulators; checksums; storage bytes; accept and reject decisions.
- Float chains (gamma, calibration, interpolation, FFT) on both targets are judged against an independent higher-precision reference with a derived bound. The verification owner sets the bound before seeing Rust results and states C's own error against the same reference.
- Expected outputs come from C execution, captures or independent oracles. They are never regenerated from Rust.
- The existing host tests build selected F072 files with per-test stubs. Nothing builds the F303 configuration on the host today. The reference oracle (T02) states its real scope per subject.

## 6. Budgets and experiments

F072 flash, bytes, from the C map: retained C is 22,495 (startup 800, kernel 1,429, HAL 2,332, USB 3,926, FatFs 5,918, libgcc 5,828, newlib 104, `hardware.o` 2,158). That leaves 75,809 for Rust and glue. The C code being replaced occupies 73,873. After about 1,000 B of glue and a 1,000 B reserve, Rust must be no larger than C for the same function.

| ID | Question | Gate |
|---|---|---|
| E1 | Fixed flash and static RAM of the retained C backend plus FFI glue and executor on F072 | Fixed cost ≤ 23,500 B, which leaves ≥ 74,800 B for the Rust application. Above that, reopen. |
| E5 | F072 RAM: size of the two task futures, worst call depth with FatFs and nested interrupts, overflow strategy, DFU magic slot kept clear | Sum of static data, futures and measured worst stack ≤ 16,384 B with ≥ 128 B margin. |
| E6 | Code density: thumbv6m size of each ported module against its C object (`vna_math.o` 1,984, `dsp.o` 576, `data_storage.o` 654, then larger ones) | Ratio ≤ 1.00: continue on stable. Above 1.00: build the standard library with immediate-abort panics on a pinned nightly and re-measure. Still above 1.00 projected for the whole image: escalate to the owner with options (keep named modules in C on F072, or a scope decision). |
| E2 | Audio interrupt path on thumbv6m including the float adds: exact accumulators, instruction count against 250 µs at 48 MHz | Within 10% of C's instruction count; above that, tune (per-crate optimization level, hand tuning) before acceptance. Hard limit: worst case ≤ 150 µs. |
| E4 | Whole-MCU emulation | No emulator is installed on the build host. Evaluate only if a named scenario needs it. |

E3 (register-level F303 I2S in Rust) is withdrawn with the pure-Rust board crates.

## 7. Process

- **Review rule.** A reviewer must be a different underlying model from every model that authored the scope. Approval is bound to a commit and a path scope. Later semantic changes need renewed review. This covers firmware, tests and oracles, fixtures, simulator code, build logic, C glue, linker scripts, integration and conflict resolution, the design documents, and the lead's own edits. `INDEX.md` is a status record the lead keeps current on `master`; it is not a reviewed scope.
- **Review before landing.** From revision 2 on, a change is reviewed at a pinned commit on its worktree branch and lands with `git-land` only when its HEAD is fully covered by approvals. A branch awaiting review is not yet ready, so it does not conflict with the rule against leaving finished work unmerged. Commits that landed before this revision (workspace skeleton, boundary, baseline, inventory, first storage port) are reviewed where they are and fixed forward.
- **Interfaces.** Changes to `vna-hal` need the lead's agreement and a review before dependents build on them.
- **Toolchains.** Rust 1.99.1 stable pinned in `rust/rust-toolchain.toml`, `Cargo.lock` committed, `--locked`. GCC Arm Embedded 8-2018-q4 for all C. A nightly toolchain only through the E6 gate, pinned by date.
- **Hardware.** One NanoVNA-H (F072, serial 400). The owner's approval covers the C candidate window only. Every hardware check is BLOCKED until a Rust flashing approval exists; F303 hardware checks are BLOCKED until a board exists. Interrupt priorities stay as the retained C sets them; worst-case service time, missed halves and stack high-water are hardware measurements for the handoff.
- **DMA placement.** F303 CCM RAM is CPU-only. DMA buffers (audio, display/SD workspace) stay in main RAM; the linker script asserts it.

## 8. Changes from revision 1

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
| No gates on experiments | | Gates in section 6 |
