# Rust port: architecture decision memo

Status: adopted 2026-12-08 by the campaign lead (Cairn campaign `nanovna-rust-port`).
Open experiments are listed in section 6. A result that contradicts an assumption here reopens the affected section.

Baseline C source: `master@cb6427c9c20002ebe26efd55808e50daee837bce` (firmware 1.2.50 plus the four landed C fixes).
The feasibility study used `72aabdc0`, which predates those fixes. The port specification is the current baseline.

## 1. Decision

Build a new Rust firmware in `rust/` beside the C source. It does not link ChibiOS or the C application.

- **Portable core.** All instrument behavior is `no_std`, allocation-free Rust that depends only on `core` and small portable crates: DSP, sweep, calibration, storage formats, console protocol, Touchstone and CAL files, plot, UI and measurement modules.
- **Low hardware boundary.** The boundary is at bus and peripheral level: I2C write, SPI transfer, GPIO, audio sample blocks, flash page erase/program/read, CDC byte pipe, ADC, RTC, time. Device drivers above it (Si5351, TLV320AIC3204, LCD controllers, SD over SPI, touch) are production Rust and run in the host harness against device models.
- **Async tasks on one stack.** The sweep/UI flow and the console are cooperative `async` tasks. Interrupts do the hard-real-time work and wake tasks. There are no thread stacks. The same task code and scheduler run on the host under virtual time.
- **Thin board crates.** `nanovna-h` (STM32F072, `thumbv6m-none-eabi`, software float) and `nanovna-h4` (STM32F303, `thumbv7em-none-eabihf`) hold startup, clocks, interrupt handlers, register-level bus implementations and the linker layout.
- **Retained C: FatFs only.** ChaN FatFs stays as a C library behind a Rust wrapper that owns the volume, the open file and the shared workspace. The disk layer is Rust.

## 2. Why

| Objective | How this choice serves it |
|---|---|
| Correct behavior, compatibility | The C firmware runs on the host as a reference oracle. The Rust core runs the same scripted scenarios through the same boundary. |
| Testability from the start | The boundary is low, so drivers, protocol, storage and UI are all exercised by the harness. Interleavings are controlled at await points. |
| Fit on F072 | RAM is the tightest resource (16 KiB, 184 B static headroom in C). One stack replaces three (C reserves 1,024 B + 442 B thread areas plus main and exception stacks). Dropping ChibiOS frees flash for Rust overhead. Flash fit is not yet proven: experiment E1. |
| Dependable acquisition | Audio DMA half-buffers (250 µs at 192 kHz, 48 frames) are processed in the interrupt handler with integer arithmetic, as in C. Tasks never sit on the sample path. |
| Maintainability | Shared-workspace ownership (display cells, FatFs volume and file, DMA) becomes a type-level owner instead of a convention. Unsafe code is confined to board crates and the FatFs wrapper. |
| Effort and risk | Hardware-independent work can start in parallel now. Board bring-up risk is concentrated in two small crates. |

## 3. Rejected alternatives

1. **Hybrid, incremental replacement under ChibiOS (the study's sequence).** Lowest driver risk, because qualified C drivers stay. Rejected as the main path: every step adds FFI and layout coupling, the host harness would need C and ChibiOS stubs for everything it touches, F072 has 3,632 B of flash headroom for duplicated runtime support, and the largest step (replacing the kernel) still comes last. Kept as a fallback for a single driver that cannot be qualified in Rust.
2. **Greenfield on the full `embassy-stm32` HAL.** The released 0.6.0 omits F303 I2S. HAL generics cost flash on F072 and hide DMA buffer placement. Individual pieces (PAC, USB driver) may still be used if E1 shows they fit.
3. **Threaded RTOS or RTIC.** Threads need stacks, and RAM is the scarce resource. Modal UI flows are simpler as async state machines. Host determinism is harder with preemptive threads.
4. **Mechanical C-to-Rust translation.** Produces unsafe, untestable code and keeps the ownership problems found by the architecture review.
5. **Rust filesystem.** No mature `no_std` crate provides writable exFAT with long filenames, which H4 requires. Writing one is disproportionate risk.

## 4. Compatibility and numerics

- Flash storage starts at `0x08018000` (H) and `0x08023800` (H4). Linker scripts assert the real boundary. The empty H4 section at `0x0801c800` in the C linker script is not used.
- Config, slot and CAL byte layouts and the aligned-word checksum are preserved and pinned by byte-level fixtures taken from C and from device backups. The checksum's read of final-word padding is encoded as a type-level precondition.
- USB identity, console text and binary replies, and Touchstone output are preserved unless the inventory classifies a C behavior as a known defect.
- Integer DSP is bit-exact to C on both targets.
- Float results on F072 are bit-exact to C (software float is deterministic).
- Float results on F303 are judged against an independent higher-precision reference with a derived error bound. The C build contracts multiply-add and Rust does not, so matching C bit-for-bit is not the criterion. The verification owner sets the bound before seeing Rust results.
- Expected outputs come from C execution, captures or independent oracles. They are never regenerated from the Rust implementation.

## 5. Simulation

1. **Host instrument simulator (build).** Real Rust core and drivers, deterministic scheduler, virtual time, device models (synthesizer, codec, LCD, SD card, flash, touch, CDC), a DUT signal model that produces audio samples, scripted commands, fault injection, framebuffer capture.
2. **Target-function execution (build).** Functions from the linked ARM images run under Unicorn for both ABIs: numerics, stack depth, instruction counts for the audio interrupt path. Starts from the study's kit.
3. **Whole-MCU emulation (evaluate, E4).** Only if an existing emulator can run the final images far enough to check startup, clocks and the first bus traffic.

Simulation models event order and data. It does not measure interrupt latency, codec framing, synthesizer settling or RF accuracy. Those are hardware checks.

## 6. Open experiments

| ID | Question | Decides |
|---|---|---|
| E1 | Fixed flash and RAM cost on F072 of runtime + USB CDC + FatFs + software float + SPI skeleton, against the C map | Executor and USB stack choice; whether a nightly toolchain is needed; flash budget per subsystem |
| E2 | Rust audio interrupt path on `thumbv6m`: bit-exact to C, instruction count against the 250 µs budget | Whether the DSP inner loop needs hand tuning |
| E3 | F303 I2S slave receive with circular DMA at register level | Resolves the HAL gap without a HAL dependency |
| E4 | Can an existing emulator boot the final images usefully | Whether whole-MCU emulation is worth building |

## 7. Process decisions

- **Review rule.** A reviewer must be a different underlying model from every model that authored the scope. Approval is bound to a commit and a path scope. Later semantic changes need renewed review.
- **Trunk first.** Rust port work lands on `master` under `rust/`, `tests/` and `docs/rust-port/` through `git-land --check`, then gets its cross-model review at the landed commit. A scope counts as accepted only when the review ledger shows approval at its current revision. Findings are fixed forward. Reason: the repository rule is that no agent leaves an unmerged branch, and continuous integration keeps parallel workers on one interface. Changes to the hardware boundary traits or to existing C sources need the lead's agreement before landing.
- **Toolchains.** Rust 1.99.1 stable pinned in `rust/rust-toolchain.toml`, `Cargo.lock` committed, builds use `--locked`. GCC Arm Embedded 8-2018-q4 for C (reference firmware and FatFs).
- **Hardware.** One F072 unit is on the bench (host `archon`). H4 availability is unknown. Hardware checks without a board are marked BLOCKED with a handoff, never inferred from simulation.
