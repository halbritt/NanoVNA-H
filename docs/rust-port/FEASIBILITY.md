# NanoVNA Embassy port: independent feasibility assessment

Assessed plan: `docs/rust-port/EMBASSY-PORT-PLAN.md` (identical in scope to
https://artifact.harm.org/yc5tn8/nanovna-embassy-port-plan.html).
Plan baseline: `b4c28ab544f0f499b928e83653fee06b19c6ae9e` (`b4c28ab5`; the
assignment text's `...44f4f4...` hash does not resolve in this repository).
Assessed checkout: `/home/halbritt/git/NanoVNA-H`, `master@9ee62288fe81f83e0476382fc678ff2e1e27e917`,
clean worktree, equal to `origin/master` when assessed.
Assessment method: direct source inspection, reproduced builds at `9ee62288`,
a new Embassy transport-slice link for both MCUs, pinned-crate source
inspection, and three independent delegated reviews (runtime/concurrency,
resources/drivers, verification/delivery) whose decisive claims were
cross-examined against source or build output. No hardware was flashed.
No production code was changed. Probes live outside the tree under
`~/.cache/build/embassy-probe-feas/` (Appendix A).

Evidence classes used below: **[build]** reproduced in this assessment,
**[source]** inspected source (repo or pinned crate), **[history]** recorded
measurement from an earlier commit, not re-measured, **[estimate]** derived
arithmetic with stated uncertainty, **[unknown]** no evidence yet.

---

## 1. Decision

### 1.1 NanoVNA-H4 / STM32F303, complete instrument — **Proceed, only with the changes in §6**

Confidence: **medium** for offline completion (fits, links, passes adapted
gates); **low** for hardware correctness until a board exists, because no
physical H4, flash authorization, or timing/RF instruments are available
(`docs/rust-port/HARDWARE-HANDOFF.md`, blockers `hw-h4-absent`,
`hw-rust-write-auth`).

Decisive reasons:

- The application fits with a credible, but smaller, margin than the plan
  states. The current instrument at `HEAD` is **127,448 B** with **17,960 B**
  free below the 145,408 B ceiling **[build]**, not 124,252 B / 21,156 B.
  The old board layer that Embassy replaces costs **20,819 B** by map
  attribution **[build]**. A real linked Embassy slice (interrupt executor,
  stock TIM2 time driver, stock USB CDC-ACM, `BufferedUart`, pipe, RCC)
  costs **17,872 B** on F303 **[build]**. The remaining custom drivers must
  still be added, so the plan's "add about 8–12 KiB" is contradicted, but a
  fit inside 145,408 B with roughly 9–15 KiB spare is credible **[estimate]**.
  §3 gives the arithmetic and its uncertainty.
- Main-SRAM scarcity is real today (**836 B** free **[build]**) and the
  `GRAPH` → CCM move is sound: `GRAPH` is **8,062 B**, all-zero by
  construction, CPU-only in use, and frees enough main SRAM for the Embassy
  statics (probe statics + task futures: about **2,180 B** **[build]**).
- The runtime split (synchronous foreground, preempting `TIM7`
  `InterruptExecutor` for USB/USART only, audio in its DMA IRQ) has no
  demonstrated deadlock and preserves the audio deadline at both targets'
  clock rates, **provided** priorities are explicitly programmed and
  masked sections stay short (§4). Two specification gaps are load-bearing
  and must be fixed in text before M1: the custom TIM2 driver must extend
  the 32-bit counter to Embassy's never-wrapping `u64` (the plan never
  describes this), and foreground `delay()`/ring waits must be defined as
  TIM2 deadline waits with interrupts enabled.
- The plan's custom USB device layer over `embassy-usb-driver` is the wrong
  size of solution. The three byte-exactness gaps in stock `embassy-usb`
  0.6.0 are each a small patch to that crate **[source]**. Building a new
  control-transfer state machine (about 800–1,500 lines with tests) to
  avoid a three-edit fork is not justified (§5).
- The milestone order can waste the whole migration: the first whole-image
  resource and stack gates sit at M6, after five driver milestones, and
  M7 deletes the retained backend before M8 hardware qualification.
  Both must change (§6).

This verdict also requires an explicit decision record superseding
`DECISION.md` revision 5. That memo deferred pure-Rust board crates until
"that target has a board, a flashing authorization and instruments for I2S
and timing, and when E1 and E5 show margin" (`DECISION.md:106`). None of
the hardware conditions is met today. Proceeding means accepting that the
entire F303 board layer is built and verified only under emulation until
hardware arrives, with the retained backend kept as the shipping fallback
until then. That is an owner decision (§8), not a technical impossibility.

### 1.2 NanoVNA-H / STM32F072, complete instrument — **Stop**

Confidence: **high**. This is a demonstrated contradiction, not a risk.

The full standalone Rust instrument overflows its flash at `HEAD` by
**28,716 B** (link error, final load section; implied image about
127,016 B against the 98,304 B ceiling) **[build]**. Replacing the runtime
cannot close this: the entire removable board layer on F072 is worth at
most about 15 KiB gross before the replacement's own cost
(`docs/rust-port/E1-size.md` attribution), and the Embassy transport slice
alone links at **17,912 B** on `thumbv6m-none-eabi` **[build]** — more than
the retained-C subset it would displace. Even a hypothetical zero-cost
board layer leaves the image more than 13 KiB over. No ordering, tuning
lever (compiler-builtins, `-Os` retained C, nightly immediate-abort —
all already measured at hundreds of bytes in `E1-size.md`), or Embassy
choice changes this without removing features or saved-data slots.
Standalone C stays the F072 production firmware, as already settled in
`docs/rust-port/INDEX.md`. The M8 "F072 decision gate" should be replaced
by recording this stop decision at M0 and deleting dual-target full-image
work from M1–M6 exit criteria.

### 1.3 Reduced-feature F072 — **Defer; label as a different product**

A reduced F072 build is a different product scope, not a consolation
result for §1.2. One such product already exists on the retained backend:
the landed headless F072 instrument (`--features headless`, framed binary
v1 over USB, no panel UI), reproduced here at **27,160 B** flash and
12,472 B static SRAM **[build]**. An Embassy version of that headless
build would very likely fit (71,144 B of flash headroom absorbs the
Embassy slice), and — unlike H4 — a physical F072 unit exists on the bench
(`DECISION.md:183`), so it could become the first hardware-qualified
Embassy target if Rust flash authorization is ever granted for it.
But nothing requires it: the headless build already works offline on the
retained backend, and migrating it does not advance the H4 instrument.
Recommend: defer unless the owner wants it as a deliberate Embassy
proving vehicle (§8). The older serial-UI studies (71,908 B / 69,428 B,
unlinked, no shipping authorization) remain studies, not evidence for any
scope decision.

### 1.4 What "complete the port" must mean

Four questions the plan bundles together, separated:

| Question | This assessment's reading |
|---|---|
| Remove ChibiOS from shipped firmware? | Yes — the requirement that justifies the work. |
| Remove C board code (`board.c`, `hardware.c`, `usbcfg.c`, `rust/backend/*.c`)? | Yes for board support; this is the bulk of the custom-driver work. |
| Remove all C? | **No.** `vna-fatfs` still compiles `FatFs/ff.c`(+`ffunicode.c`) with GCC 8.2.1; there is no mature `no_std` writable exFAT+LFN replacement (`DECISION.md:112`). The GCC toolchain stays in the build even after M7. The plan is a ChibiOS/board-code removal, not a C removal, and should say so. |
| Compiler runtime (`libgcc.a`/`libc_nano.a` vs compiler-builtins)? | F303 (hard-float): either works; division helpers only. F072: only matters for a reduced build (§1.3); `libgcc` preserves the measured audio margin and smaller stack (`E1-size.md:248`), at the cost of keeping the `retained-lld` stripping trick. `mem*`/`strchr` are not blockers on F303: `FatFs/ffconf_303.h:324` sets `FF_USE_STRINGLIB = 0`, so `ff.c:723-730` maps `strchr` to its own `chk_chr` and `memcpy`/`memset` to internal helpers (by contrast, `FatFs/ffconf_072.h:324` sets `FF_USE_STRINGLIB = 1`, which is why `DECISION.md:99` notes F072 FatFs needs `strchr`). |
| Synchronous application core? | Keep. The `async` size evidence in `DECISION.md` §3 item 8 stands and was not contradicted by anything found here. Embassy is justified, if at all, as a board/transport layer under the existing synchronous core — which is what the plan proposes. An all-async rewrite is not required and not recommended. |

The original request behind the plan was not found in the repository
(the plan text asserts "the user's requirement to complete the Rust port
on Embassy", `EMBASSY-PORT-PLAN.md:132`). This assessment therefore
treats *remove ChibiOS and C board code while preserving the instrument*
as the requirement, and *Embassy specifically* as the owner's chosen
mechanism whose value is assessed in §5.4. If Embassy itself is the
requirement, §5.4's alternative comparison is moot but every other
finding stands.

---

## 2. Baseline, drift, and what previous approvals established

### 2.1 Checkout and drift since the plan baseline

`git log b4c28ab5..HEAD`: 86 files changed, +13,285/−884. The firmware
application code is essentially unchanged in size terms (production H4
binary is byte-identical from `347543a7` through `48e16fab` per
`INDEX.md:13`, and reproduced here at 127,448 B). The drift that matters
for this plan:

- Already landed, still listed as open/M0 work in the plan body (the
  plan's landing note at `EMBASSY-PORT-PLAN.md:6` acknowledges most):
  `H4-DMA-recovery`, `H4-stack-current` (exact-ELF static profile pinned
  in `rust/checks/size/stack/h4.toml` with release/DWARF hashes), H4
  linked flash/scan/exFAT/touch checks, F303 host-sim wiring
  (`tests/host-sim/scenarios/S0_h4.scn`, RLE8 capture comparison), the
  five-slot headless F072 instrument and `nanovna_serial` client.
  M0 must be restated as a regression gate on `HEAD`, not as new work.
- Still true and central: zero `embassy-*`/`stm32-metapac` entries in
  `rust/Cargo.toml` or `rust/Cargo.lock` **[build]**; every board function
  still runs on ChibiOS under `rust/backend/` + `rust/boards/retained.rs`;
  hardware gates `hw-h4-absent` and `hw-rust-write-auth` still block all
  physical qualification.
- Plan size figures are stale in the optimistic direction on both targets
  (§2.2, rows C1 and C3). That is drift, not a plan-authoring error — but
  M0 must re-pin every number before any gate references them.

Baseline reproduced at `9ee62288` for this assessment **[build]**:
`rust/run test` (host suites, exit 0), `rust/run instrument`
("Instrument links and 24 linked scenarios passed in 108.1 s", with the
F072 production link failing only on flash overflow and the H analysis
link confined to a temp directory), `rust/run size` on the default
(non-instrument) board images, plus the direct instrument/headless
builds in §3. `BOOT_PYTHON` was the Unicorn 2.1.4 venv at
`~/.cache/nanovna-rust-feasibility/link-probe/venv/bin/python`;
`CARGO_TARGET_DIR` under `~/.cache/build/nanovna-rust-port/`.
Note for all future gates: `rust/run size|boot|transport` build the
**plain** image without `--features instrument` (flash 23,088 B /
23,632 B reproduced). Only `instrument` and `check-headless` link real
firmware configurations. Any size claim must name its configuration.

### 2.2 Claims and evidence

Demonstrated contradictions are separated from unresolved risks.
"Consequence" states the effect on the verdict if the claim is used
as written.

| # | Plan ref | Claim | Finding | Evidence | Consequence |
|---|---|---|---|---|---|
| C1 | §2.4, §3.3 | H4 image 124,252 B, 21,156 B free | **Contradicted (stale).** 127,448 B, 17,960 B free at `HEAD` | [build] §3.1; `INDEX.md:13` | Headroom overstated by 3,196 B; re-pin at M0 |
| C2 | §0, §1.1 | H4 app ceiling 145,408 B (`0x08023800`) | Correct. Saved data computed from `hardware.h:208-213`; patched linker enforces it | [source] `NANOVNA_STM32_F303/STM32F303xC.ld:22`, `rust/boards/build.rs:136`, `rust/backend/invariants.ld:1` | Ceiling stands |
| C3 | §2.4, §3.3 | F072 image 125,248 B, +26,944 B over | **Contradicted (stale, worse).** Overflow 28,716 B at `HEAD` | [build] §3.1 | Strengthens §1.2 stop |
| C4 | §3.3 | Remove ~7.6 KiB, add ~8–12 KiB, "comfortably fits" | **Contradicted.** 7,616 B is only kernel+HAL+USB. Full removed board layer is 20,819 B incl. Rust glue. Measured Embassy transport slice alone is 17,872 B (F303) before I2C/SPI/I2S/ADC/RTC/flash drivers | [build] §3.2–3.3 | Fit still credible for H4, margin roughly halved; F072 argument collapses further |
| C5 | M6 exit | "≤135 KiB leaving ≥10 KiB reserve" vs 145,408 B | **Contradicted arithmetic.** 135 KiB = 138,240 B leaves 7,168 B (7 KiB). A 10 KiB reserve caps the image at 135,168 B (132 KiB) | [source] plan text | Acceptance gate is self-inconsistent; fix before use |
| C6 | §3.3 | 836 B H4 main-SRAM headroom | Correct and reproduced: 37,176 static + 2,304 PSP + 640 MSP = 40,120 of 40,956 below DFU word | [build] size-report | SRAM relief is genuinely required |
| C7 | §3.3, M6 | `GRAPH` ~8,060 B into 8,192 B CCM, frees main SRAM | Correct within 2 B: symbol is 8,062 B (`0x1f7e`) at `HEAD`; 130 B CCM spare. All-zero init valid; no DMA consumer found | [build] nm; [source] `vna-core/src/plot/mod.rs:85`, `map.rs:16`, `boards/nanovna-h/instrument.rs:121` | Feasible; needs M1 linker+zeroing+assert work (§3.4) |
| C8 | §1.1 | Legacy F303 `flash7@0x0801C800` leaves an "unused 28 KiB gap" | **Misleading.** That range is inside the application window and the current 127,448 B image already occupies it; there is no extra flash | [source] linker + `hardware.h` (C2) | Do not budget the "gap"; plan narrative should be corrected |
| C9 | §3.2 | Stock `embassy-stm32` TIM2 driver forces 16-bit `ARR`, conflicts with 32-bit `TIM2->CNT` | Correct: `gp16.rs:132` writes `ARR=u16::MAX` | [source] `embassy-stm32-0.6.0/src/time_driver/gp16.rs` | Custom driver justified — but see C10 |
| C10 | §3.2, M1 | Custom "native 32-bit TIM2 `embassy-time-driver`", "`now() == TIM2->CNT` lock-free" | **Contradicted as specified.** `embassy-time-driver 0.2.3` requires `now() -> u64`, monotonic, "never" overflowing; 32-bit counters **must** be software-extended. Zero-extending `CNT` wraps at 2^32/100 kHz ≈ 11.9 h. The plan describes no extension, no coherent-read protocol, no distant-alarm rule | [source] `embassy-time-driver-0.2.3/src/lib.rs` `Driver::now` contract | Blocker-grade spec gap; feasible with period extension (§4.4) |
| C11 | §3.2, M2 | Stock `embassy-usb` cannot emit `bcdUSB 0x0110`, 67 B config, EP1/EP2 order → custom CDC-ACM over `embassy-usb-driver` needed | Premise correct, conclusion **not justified**. `UsbVersion` has only `0x0200/0x0210`; CDC class omits Call Management and allocates the interrupt EP first. But the builder accepts explicit endpoint addresses, so a fork patch (version variant + 5 B descriptor + fixed addresses) is about three edits vs 800–1,500 new lines | [source] `embassy-usb-0.6.0/src/builder.rs:14,542`, `class/cdc_acm.rs:250`, `embassy-stm32/src/usb/usb.rs` `alloc_endpoint` | Replace custom device layer with patched crate (§5.1) |
| C12 | §3.2 | `embassy-stm32` omits I2S for `stm32f303cc`; metapac `SPI2=spi_v3` lacks `I2SCFGR/I2SPR` | Correct for F303. **Incomplete for F072:** there `SPI2=spi_v3_i2s` with `I2SCFGR` at +0x1C, and `embassy_stm32::i2s` exists — but its async-streaming API and `PcmShortSync` semantics do not match the proven raw `0x0DB0` + circular HT/TC IRQ design | [source] `stm32-metapac-21.0.0` `pac.rs` (both chips), `spi_v3.rs`/`spi_v3_i2s.rs`; `embassy-stm32/src/i2s.rs:39` | Custom PAC I2S justified on both, for different reasons (§5.2) |
| C13 | §3.1 | F072: audio at prio 2 "guarantees" executor (3) can never starve 250 µs audio | Directionally correct vs TIM7 only. The complete bound also includes TIM2 (plan 0), USART1 (1), PRIMASK sections, and — on F303 — USB at equal priority 3 and ADC at 2. Plan never composes the bound | [source] §4.1–4.2 | Not a blocker at measured costs; must be stated as a composed budget, not a priority slogan |
| C14 | §3.1, M1 | Single `.stack` = 2,944 B (H4) / 2,432 B (H) = old PSP+MSP | **Unsupported.** No Embassy ELF exists to bound TIM7 poll depth nested above the deepest foreground frame, plus audio/TIM2 frames and F303 FP stacking. Current static bounds are PSP 2,172/2,304 and MSP 464/640 on separate stacks | [source] `rust/checks/size/stack/h4.toml`; [unknown] poll depth | Stack must be sized from a new bound; CCM-freed SRAM removes any need to fix it at 2,944 B (§4.6) |
| C15 | §3.1, M2 | "Lock-free" 64 B/128 B rings on F072 | **Inaccurate for Embassy types.** ARMv6-M has no CAS; `embassy-executor 0.10.0` selects critical-section task state there, `embassy-sync` cross-context types need `CriticalSectionRawMutex` (PRIMASK, copies under mask). A hand-written SPSC ring using only atomic load/store *can* be lock-free | [source] `embassy-executor/src/raw/mod.rs`, `state_critical_section.rs`; [build] F072 probe links | Wording and masked-time budget must be fixed; consequence is small if copies are bounded (§4.5) |
| C16 | §3.2 (I2C, ADC) | Stock HAL lacks dynamic `TIMINGR` switch/4837afc recovery and F3 ADC watchdog | Correct in the pinned sources; custom PAC ports are transliterations of existing C/Rust glue, not new algorithms | [source] `embassy-stm32/src/i2c`, `src/adc/f3.rs`; `rust/backend/board_glue.c:196` | Bounded custom work; keep |
| C17 | §3.2 (SPI) | Embassy SPI/DMA can host `Spi1Dma` preserving join semantics | **Unresolved risk.** Embassy async DMA brings its DMA IRQ at **priority P0 by default** (`Config::bdma_interrupt_priority` on F303/F072 `bdma`), which would preempt audio; plan never mentions it. The retained polled join has no DMA IRQ at all | [source] `embassy-stm32/src/lib.rs:360`, `stm32f303cc/pac.rs:381` | Either keep PAC polled DMA (recommended) or explicitly deprioritize; must be decided in M4 text (§4.1, §5 table) |
| C18 | §4 M1–M6 exits | Adapted Unicorn checks verify the Embassy board | Partially true. The harnesses run production code but intercept exactly the layer being replaced (`vna_stream_*`, `chThdSleep`, queue waits, direct IRQ calls, scripted timers). `rust/run check` does not even run `boot/transport/boundary/stack/negative/h4_i2c` | [source] §5 of verification review; `rust/checks/{boot.py,transport.py,instrument_stack.py,h4_i2c.py}`, `rust/run:115` | Verification rewrite is a first-class cost, under-budgeted in plan (§6) |
| C19 | M3 exit | Unicorn verifies "cycle & stack budget (≤150 µs on F072)" | **Contradicted.** Unicorn has no cycle timing, NVIC, DMA contention, or flash wait states; repo itself bars E2 acceptance until the cycle model is frozen and demands hardware DWT evidence | [source] `VERIFICATION.md:446,484`, `DECISION.md:157` | Reword to instruction-count budget offline; 150 µs/missed-half claims move to hardware |
| C20 | Header | "Stage-1 APPROVED, Gate-2 PASS" | Those reviews approved the **spec text** (and earlier found blocking text defects). No Embassy binary existed. `DECISION.md` R01–R09 approved the opposite (retained-C) architecture | [source] plan landing note; `DECISION.md:5,106` | Prior approvals establish text quality, not feasibility. This report is the first build-backed check |

Unresolved risks (not contradictions): TIM7 maximum poll duration and
Embassy stack depths [unknown until a board ELF exists]; F303 clock-tree
details under `embassy-stm32` RCC (USB /1.5, `I2C1SW`, `PRFTBE` — the
plan's claims here are plausible crate readings, unverified by a running
init); I2S `PCMSYNC` electrical truth (C sets the bit beside a "short
sync" comment, `i2s.c:56` in both board dirs; only a scope capture
resolves it); all RF accuracy, USB enumeration against real hosts, and
interrupt-latency behaviour [unknown until hardware].

---

## 3. Resource budgets

Toolchain for every build in this section: Rust 1.99.1 pinned by
`rust/rust-toolchain.toml`, workspace release profile (`opt-level=z`,
`lto=true`, `codegen-units=1`, `panic=abort`), GCC Arm Embedded
8-2018-q4 (8.2.1) for retained C and FatFs, `rust/checks/size-report`
for flash/SRAM accounting. Embassy probe used the plan's exact pins:
`embassy-executor 0.10.0`, `embassy-stm32 0.6.0`, `embassy-time 0.5.2`,
`embassy-time-driver 0.2.3`, `embassy-sync 0.8.0`, `embassy-usb 0.6.0`,
`embassy-futures 0.1.2`, `stm32-metapac 21.0.0`, `cortex-m-rt 0.7.7` —
all resolve and build together for both targets **[build]**. The local
cargo cache alone was *not* sufficient (missing
`embassy-time-queue-utils`); `cargo fetch` online completed the graph,
so M0 needs one online fetch or vendoring before the tree is
offline-reproducible.

### 3.1 Reproduced baselines at `9ee62288` [build]

| Image | Config | Flash B | Ceiling B | Margin B | Static SRAM B | Stacks B | Free below DFU B |
|---|---|---:|---:|---:|---:|---|---:|
| H4 instrument | `nanovna-h4 --features instrument`, thumbv7em | 127,448 | 145,408 | +17,960 | 37,176 | PSP 2,304 + MSP 640 | 836 |
| H full instrument | `nanovna-h --features instrument`, thumbv6m | link fails | 98,304 | **−28,716** (overflow of final load section) | — | — | — |
| H headless (reduced product) | `nanovna-h --features headless` | 27,160 | 98,304 | +71,144 | 12,472 | PSP 1,792 + MSP 640 | 1,464 |
| H/H4 plain (not firmware) | default board build | 23,088 / 23,632 | — | — | 5,688 / 6,000 | as above | 8,248 / 32,012 |

Commands: `cargo build --locked --release --target <t> -p <board>
--features instrument` from `rust/`, then
`rust/checks/size-report <elf> $ARM_GCC_BIN`. The H4 binary size
(127,448 B via `objcopy -O binary`) matches `INDEX.md` exactly; its
hash differs because this build did not pin `SOURCE_DATE_EPOCH`/`VERSION`
the way the recorded reproduction did — size is the comparable quantity
here, provenance-pinned builds remain as recorded in `INDEX.md`.
C-firmware comparators **[history]** (`BASELINE.md`, `cb6427c`):
H 96,404 B (1,900 B headroom), H4 93,924 B (51,484 B headroom).

Flash boundaries verified against source, not narrative: saved data is
address-computed in `hardware.h:208-213`
(`SAVE_PROP_CONFIG_ADDR = base + total − (2 KiB + slots×slot_size)`),
giving `0x08023800` (H4: 7×16 KiB + 2 KiB below 256 KiB) and
`0x08018000` (H: 5×6 KiB + 2 KiB below 128 KiB). The legacy F303 linker
script places `flash7` at `0x0801C800`; `rust/boards/build.rs:136`
rewrites it to `0x08023800` so `invariants.ld` can assert contiguity.
The plan's M1 linker replicates the patched layout, which is correct.
There is no "28 KiB gap" of extra flash (row C8).

### 3.2 What is actually removed, retained, and replaced (H4 instrument map) [build]

`size-report --map` attribution of the reproduced 127,448 B image
(`firmware.map` from the same link):

| Owner | Bytes | Embassy disposition |
|---|---:|---|
| Other Rust (app/core/drivers) | 93,180 | kept unchanged |
| FatFs (`ff.o`+`ffunicode.o`, C) | 11,223 | **retained** (§1.4) |
| ChibiOS kernel/port/OSAL | 1,512 | removed |
| ChibiOS HAL + USART | 2,320 | removed |
| ChibiOS USB + `usbcfg` | 3,784 | removed |
| Startup and board (C) | 944 | removed |
| `hardware.o` (C register drivers) | 1,802 | removed |
| `board_glue.o` (new C) | 2,596 | removed |
| `spi_bus.o` (new C) | 1,014 | removed |
| Rust retained HAL adapters | 3,961 | replaced (new board code) |
| Rust SPI/disk seam | 2,392 | replaced |
| Rust scheduler/time glue | 494 | replaced |
| `libgcc` | 1,312 | retained or builtins (§1.4) |
| newlib | 220 | mostly removable |
| critical-section, panic, alignment | 694 | recurs in some form |

Gross board layer to be replaced: **20,819 B**
(13,972 C/ChibiOS + 6,847 Rust glue). The plan's "remove ~7.6 KiB"
counts only 7,616 B of it (kernel+HAL+USB) and its "add 8–12 KiB"
must therefore cover *all* replacement drivers, not only executor+USB.
On F072 the retained-C composition differs (`BASELINE.md`: kernel
1,429 + HAL 2,332 + USB 3,926 + `hardware.o` 2,158 + startup 800 +
glue from `E1-size.md`), gross removable ≈ 15 KiB before replacement —
the basis for §1.2.

### 3.3 Measured Embassy slice and candidate estimate [build]+[estimate]

Probe (`~/.cache/build/embassy-probe-feas`, Appendix A): one binary per
target containing `cortex-m-rt` entry, `embassy_stm32::init` (default
RCC), an `InterruptExecutor` on `TIM7`, a USB task running stock
`embassy-usb` `UsbDevice::run()` + `CdcAcmClass` echo over
`embassy_stm32::usb::Driver`, a `BufferedUart` USART1 task, an
`embassy-sync` `Pipe` (128 B), `Timer` use (forces the timer queue),
stock `time-driver-tim2`, and rooted static buffers at plan sizes
(64 B UART, 128 B USB). Foreground is a WFI placeholder. This is a
transport slice, deliberately short of I2C/SPI/I2S/ADC/DAC/RTC/flash,
real clock configuration, and any application code.

| Probe result | F303 (thumbv7em) | F072 (thumbv6m) |
|---|---:|---:|
| Binary (objcopy) | 17,872 B | 17,912 B |
| `.data`+`.bss` | 80 + 2,100 B | 80 + 2,092 B |
| USB task pool (future) | 1,208 B | 1,208 B |
| UART task pool | 208 B | 208 B |
| Executor + pipe + wakers + misc statics | ≈760 B | ≈750 B |

Symbol-level attribution undercounts generics (poll code inlines into
task futures), so the binary total is the authoritative figure.

Candidate H4 estimate **[estimate]**: 127,448 − 20,819 (board layer) +
17,872 (transport slice incl. startup/RCC) + custom drivers not in the
slice. Those drivers replace logic whose current Rust+C form is roughly:
I2C ≈600 B, SPI/DMA ≈1,000 B, I2S/audio glue ≈350 B, ADC/DAC/GPIO/EXTI
≈700 B, RTC ≈500 B, flash ≈250 B, clock/system/DFU ≈400 B (from
`E1-size.md` adapter tables, F072 numbers; F303 similar). Rust PAC
re-implementations at 1.2–2× those figures give **5–9 KiB**, plus
Embassy module code if stock SPI/I2C/ADC drivers are used instead of
PAC (unmeasured; each pulls DMA/async machinery). Total candidate:
**≈130,000–136,000 B**, i.e. **9–15 KiB below the ceiling**.
Uncertainty: ±4 KiB, dominated by driver implementation choices and
inlining shifts when the real `vna-app` calls replace probe call shapes.
That is a fit, but it is *not* "comfortable" under the plan's own M6
target once the reserve arithmetic is corrected (row C5): at the top
of the range the 10 KiB reserve is already consumed. A linked
full-board slice (probe P3, §7) is required before committing; a
minimal executor noop establishes only dependency compatibility, which
this probe has now done for both targets.

For F072 the same slice (17,912 B) already exceeds the gross removable
board layer, so the full-instrument deficit grows beyond 28,716 B
under any Embassy variant. §1.2 does not depend on the estimate band.

### 3.4 SRAM, CCM, and `GRAPH` [build]+[source]

H4 main SRAM: 40,960 B physical, 40,956 B usable (`0x20000000..0x20009FFC`,
top word is the DFU magic). Current use 40,120 B → 836 B free.
`GRAPH` is `static mut` at `boards/nanovna-h/instrument.rs:121`,
type `vna_app::Graph = plot::Plot` (`vna-core/src/plot/mod.rs:85`):
`index [[ [u16;2]; 401 ]; 5]` = 8,020 B + `DirtyMap` 20 B + scalars =
**8,062 B** linked (align 2 by type; 4-aligned as placed). Checks:

- **Initialization:** `Plot::zeroed()` is genuinely all-zero
  (`Stored::ZERO`, `DirtyMap::new()=[0;10]`, `Point::ZERO`); runtime
  `init()` only sets area size. A `NOLOAD .ccmram` section zeroed in
  `pre_init` is therefore a valid initializer, and no flash LMA is
  consumed. `cortex-m-rt` will not zero a custom section by itself —
  the explicit zero loop is mandatory, as the plan states.
- **DMA:** no DMA consumer of `GRAPH` exists. Plot rendering reads
  `index` on the CPU and draws into workspace cells; only the 4 KiB
  workspace (`spi_buffer`, main SRAM, asserted in `invariants.ld`)
  reaches SPI DMA. Screenshot/capture paths send workspace/display
  records, not `GRAPH` bytes. The retained SPI layer's CCM CPU-bounce
  (`spi_bus.c:96`, `vna_spi_ccm_tail`) must be preserved in the new
  `Spi1Dma` anyway for any future CCM transmit source.
- **Cost change:** CCM is zero-wait-state CPU-coupled RAM on F303;
  plot index traffic on the CPU does not slow. No copy is introduced.
  Stack cost unchanged (`&mut GRAPH` passes as today).
- **Growth:** 130 B CCM spare. Any `Plot` growth fails at link time
  (fail-safe), but there is no room for a second CCM resident;
  `MEASUREMENTS`/console/UI correctly stay in main SRAM per plan.
- **Clock:** F303 has no CCM-specific RCC enable (no `CCMDATARAMEN`
  field in metapac `rcc_f3v1`; the core-coupled RAM is always
  clocked) **[source]**; still, include a write/readback pattern in
  the M1 bench checklist since emulators do not model it.

Candidate H4 main-SRAM budget **[estimate]**: 37,176 − 8,062 (GRAPH
out) − (retained-board statics: SDU1 320 B, ChibiOS queues/idle ≈600 B,
glue statics ≈200 B) + Embassy statics ≈2,180 (probe) + ring/queue
growth allowance ≈500 + stack (see §4.6; even 4,096 B assumed here vs
2,944 planned) ≈ **34,800 B of 40,956 B → ≈6,100 B margin**. SRAM is
not the binding constraint after the CCM move; flash is. "No heap"
was never the question — statics and futures are the budget, and they
are now measured for the transport parts.

F072 SRAM (for §1.3 only): headless build uses 12,472 B static +
2,432 B stacks of 16,368 B usable → 1,464 B free **[build]**. An
Embassy headless variant adds ≈2,180 B statics minus removed ChibiOS
statics; tight but plausible. Full-instrument F072 SRAM was already
over-subscribed in planning (`E1-size.md` budget table leaves 48 B
for all remaining application state) — moot given §1.2.

---

## 4. Runtime model at its difficult boundaries

### 4.1 Execution and ownership [source]

Current priorities are the effective values (driver enable calls, not
only `mcuconf.h`): F072 ADC config says 2 but `adc_v1.c:40` enables the
shared `ADC1_COMP` line at 3; F303 EXTI config says 3 but
`exti_v1.c:42` redefines it to 6. `TIM7` exists with a dedicated vector
on both MCUs and is used by nothing today **[source: metapac
`pac.rs`/`device.x`]**. Shared vectors: F072 — `DMA1_Channel4_5_6_7`
(audio; channels 5–7 unused), `DMA1_Channel2_3` (SPI), `ADC1_COMP`,
`EXTI0_1`, `EXTI2_3`, `TIM6_DAC`; F303 — `ADC1_2`,
`USB_LP_CAN_RX0` (USB shares with CAN RX0; CAN clock stays off, found
via probe compile error **[build]**), grouped EXTI above 4 (unused).

| Context | IRQ / prio today → plan (H / H4) | Max uninterrupted work | Owns (proposed) | Wakes via |
|---|---|---|---|---|
| Foreground loop (Thread, MSP) | — | whole `step()` incl. FatFs calls (seconds on bad SD) | `AppState`, workspace, SPI/I2C/flash, ring producer ends | TIM2-bounded waits (§4.2) |
| TIM7 executor | — → 3 / 4 | one task poll; **unbounded in plan text** | USB + USART async tasks, ring consumer ends | USB/USART/TIM2 wakers pend TIM7 |
| Audio DMA | 3→2 / 3→3 | copy 48 u32 + DSP accumulate (§4.2) | DMA half snapshot, `Acquisition` gate | DMA HT/TC |
| USB | 3→3 / 3→3 | embassy-stm32 endpoint handler (≤64 B copy + wake) | endpoint/BTABLE state | host traffic, reset/suspend |
| USART1 | 2→1 / 2→2 | FIFO→ring copy | UART hardware state | RXNE/TXE |
| TIM2 | 2→0 / 2→2 | flag clear, period++, queue expire + pend | CCR1 alarms, CCR2 wake, overflow count | CNT compare/update |
| ADC AWD | 3→3 / 2→2 | mask AWD + latch edge | touch event word | TIM3_TRGO conversion |
| EXTI lever | 3→3 / 6→6 | latch timestamped edge | 4-entry input ring | PA1/2/3 rising |
| SPI DMA (if async) | n/a today (polled) → **P0 default in Embassy** | wake only | (avoided if polled PAC design kept) | DMA TC |

Ownership rule the plan must state explicitly: TIM7 tasks touch only
their drivers and ring ends — never `AppState`, `Console`, or `Wire`
(which holds `RefCell`, `vna-core/src/console/wire.rs:67`); the audio
IRQ touches only its snapshot, `IRQ_SUMS`, and the gate
(`boards/nanovna-h/audio.rs:39`); everything else keeps the DECISION
rev5 discipline (single-writer ≤32-bit words or lock; no ordinary
blocking call inside a masked section). Two Embassy defaults fight
the plan's table and are nowhere in its text: (1) no Embassy driver
sets NVIC priorities for you — every IRQ (USB, USART, TIM2, DMA, TIM7
itself) must be explicitly `set_priority`-ed before enable, or it
runs at reset priority 0; (2) `embassy-stm32` `Config` defaults
`bdma_interrupt_priority: Priority::P0` **[source]** (both F303 and F072 map `DMA1` to `bdma`), so any async-DMA
use preempts audio unless reconfigured. Both are one-line fixes in
M1/M4 text, but silent omission produces a system whose priority
table exists only on paper.

### 4.2 Acquisition deadline [source]+[history]

Geometry: 192 kHz sample pairs, circular DMA of 2×48 pairs
(`nanovna.h:129`, `vna-hal/src/lib.rs:112`). One half-buffer fills in
48/192,000 = **250 µs**. That is the reuse deadline: the handler must
copy and process the completed half before the DMA wraps into it, and
in practice before the *next* half flag merges (both set ⇒
discontinuity, `board_glue.c:41` `vna_audio_copy` race checks with
`CNDTR`/flag re-read). The **150 µs** figure is different: it is the
E2 acceptance gate on *processing cost alone* (`DECISION.md:172`).
Failing the gate is not the same event as missing the deadline; the
latency+masking budget is 250 µs minus processing.

F072 modeled processing **[history, T04 instruction replay,
`E1-size.md:248`]**: 136.4 µs with `libgcc`, 144.6 µs with
compiler-builtins (accumulator only; copy ≈1 µs, entry/gate a few µs
more). Composed F072 budget under plan priorities: latency sources
above audio are TIM2 (queue expire, µs-scale) and USART1 (FIFO copy),
plus the longest PRIMASK section anywhere in the system. Known
sections are short (gate word copies; `SinCosTable` publish at
`audio.rs:143` copies 192 B under mask ≈ 2–4 µs at 48 MHz;
Embassy queue operations copy ≤ ring-chunk bytes). Estimated total
latency ≪ 100 µs slack **[estimate]** — the deadline holds with
margin, *provided* no async-DMA IRQ sits at P0 doing long work and no
code introduces a long masked copy. Reverse starvation is the real
F072 cost: audio duty ≈55 % at priority 2 leaves TIM7/USB the
remainder; USB full-speed retries absorb that (today's firmware
already delays USB behind an equal-priority 136 µs audio handler).

F303 at 72 MHz with `__smlal` integer accumulation is far inside the
deadline (C path is tens of µs; no modeled number exists **[unknown]**
— probe P5 must produce the instruction count for the *full* IRQ path
including entry, copy, gate, and any FP stacking). Equal-priority
USB (3) can serialize one endpoint handler ahead of audio; ADC (2)
preempts with a trivial handler. Flash erase/program stalls fetch
from the single flash bank for *all* contexts equally (today and
proposed): blocks are lost during `save`/`saveconfig` either way and
the existing DMA-recovery design (`instrument` dma-recovery scenario)
is the mitigation — Embassy neither worsens nor fixes this, but M8
hardware checks must include a save-while-sweeping case because the
executor also stalls then (100 ms USB stall contract vs multi-page
erase time is a hardware-measurable interaction, currently
**[unknown]**).

### 4.3 Synchronous foreground under a preempting executor; delays [source]

Deadlock analysis, by wait:

- **Delays** (`delay()` up to 200 ms at codec start, 10 ms SD retries,
  1 ms idle, PLL settle now spent inside acquisition waits): the plan
  must define these as TIM2-deadline WFI loops with interrupts
  *enabled* (reviewer blocker, downgraded here to a mandatory spec
  sentence: the mechanism is standard and M1 already lists
  `BoardClock::delay`). Executor and TIM2 must be started *before*
  `vna_app::boot()` so USB enumerates during the 200 ms codec delay.
  Note the plan's "4 ms PLL delay" number is stale vs
  `vna-drivers/src/si5351/mod.rs:80` (5 ms H / 3 ms H4 settle).
- **USB console write** (100 ms stall contract): safe *iff* foreground
  waits are ring-space waits with interrupts on, so TIM7 (higher than
  Thread) drains. Deadlock interleaving to forbid in text and test:
  foreground holds a critical section or TIM7-masked state across the
  wait ⇒ pipe never drains ⇒ timeout path also blocked. Probe P3/P4
  must include a full-ring stalled-host write.
- **USART write**: unbounded by design (DECISION accepted difference;
  64 B at 300 baud ≈ 2.1 s of foreground time). Not a deadlock —
  TIM7+USART IRQ keep draining at line rate — but it is accepted
  instrument starvation and should be named as such.
- **FatFs/SD/storage**: never waits on TIM7; SPI joins synchronously
  in the foreground. USB/audio preempt freely during multi-second SD
  retries. No inversion.
- **Cancellation**: static tasks are never cancelled and foreground
  DMA uses the retained drop-join guard (§4.7), so the RV-A
  future-cancellation class does not re-enter — *as long as* nobody
  later converts foreground waits to `block_on(async …)`. State that
  prohibition; `panic=abort` also means a panic in `render()` never
  runs `Drop` (true today as well; keep render panic-free as a rule).

Long TIM7 polls: `UsbDevice::run()` polls are bounded by endpoint
work, but CDC echo/pump code written for M2 could loop internally.
Set a budget (e.g. one packet per poll, re-pend via waker) and verify
by stack paint + scenario, because on F072 TIM7 shares priority 3
with USB: each can delay the other by one full handler/poll.

### 4.4 Custom TIM2 time driver [source]

Contract (pinned `embassy-time-driver 0.2.3`): `now() -> u64`
monotonic and effectively never overflowing; `schedule_wake(at: u64)`
may wake immediately if overdue; exactly one driver may link.
`tick-hz-100_000` exists. Required design the plan must add:

1. **Extension:** free-running 32-bit `CNT` at 100 kHz + update-IRQ
   period counter. Coherent `now()` from any context (including
   IRQs above TIM2 and PRIMASK sections that defer the update IRQ):
   read period, read `CNT`, re-check (period changed, or UIF pending
   with small `CNT` ⇒ use period+1) — the stock `gp16` period/parity
   trick transplanted to 32 bits, with only the update event needed
   (no half-period compare). Failing interleaving if omitted: period
   read → wrap → small `CNT` read ⇒ time jumps back 11.9 h;
   `Timer`s fire immediately or 11.9 h late.
2. **Two clocks, one counter:** `vna-hal` `Ticks(now32)` keeps
   wrapping subtraction semantics (`CNT` low word, as today);
   Embassy `u64` is period-extended. Board `Monotonic::now()` stays
   a single `CNT` read; only the Embassy driver pays for coherence.
3. **Alarms:** `CCR1` is 32-bit. Alarms ≤ one half-period window
   ahead arm directly; distant alarms (`u64::MAX` idle, or >11.9 h
   timers) must first arm an overflow wake and re-evaluate
   (copy `gp16`'s `set_alarm` retry-on-past pattern: program
   compare, re-read `now()`, if already passed, disable and retry —
   never leave a past compare armed to fire after a wrap).
4. **Flag ownership:** one TIM2 IRQ owns `UIF/CC1IF/CC2IF` clears.
   Clearing via `SR = !sr` (stock style) is safe only if the same
   handler consumes CC2 events; the foreground `CCR2` 1 ms WFI
   arming happens inside PRIMASK, so the IRQ cannot have cleared a
   CC2 flag the foreground is about to test — but after unmasking
   the IRQ will run and must disarm `CC2IE`/acknowledge without
   disturbing a newly armed CCR1 alarm. `CCR1`/`CCR2` writes from
   two contexts (driver vs foreground wait) need one owner or one
   critical section; the cleanest form is: foreground asks the
   driver module to arm CCR2.
5. **PRIMASK/WFI:** retained form `vna_wait_for_interrupt`
   (`board_glue.c:419`) already solves test-then-sleep (pending IRQ
   wakes WFI while masked). Embassy version: compute `CCR2 = CNT +
   100` *inside* the masked section (a few cycles ≪ 10 µs tick, so
   the compare cannot be in the past; a past compare would sleep
   11.9 h), `DSB`, `WFI`, unmask, re-test condition (the `vna-hal`
   contract at `lib.rs:195` already requires re-testing). Worst-case
   latency loss stays 1 ms by construction.

Effort: a focused 200–300 line driver with wraparound unit tests
against a fake register block (P2). Feasible; currently unspecified.

### 4.5 F072 atomics and shared state [source]+[build]

ARMv6-M provides atomic 32-bit load/store but no CAS/`LDREX`.
Consequences verified by building the probe for `thumbv6m`
**[build]** and reading the pinned crates:

- `embassy-executor 0.10.0` RawExecutor selects
  `state_critical_section.rs` on this target (CAS-based
  `state_atomics_arm.rs` is for atomic-capable Cortex-M); the run
  queue also uses a critical-section mutex. Task wake
  (`pender`) pends the executor IRQ via NVIC — sound on v6m.
- `embassy-sync 0.8.0` `Pipe`/`Channel` with
  `CriticalSectionRawMutex` mask interrupts (PRIMASK) across index
  updates *and buffer copies*. Not lock-free (row C15). Masked copy
  of 64–128 B ≈ 1–3 µs at 48 MHz — acceptable against the §4.2 slack
  if chunk sizes stay as planned; the budget must be stated and the
  max masked duration measured on hardware (DWT absent on M0; use
  TIM2-timestamped trace or GPIO/scope).
- A hand-rolled SPSC byte ring with `AtomicU32` head/tail
  (load/store only, `Acquire/Release` fences) *is* lock-free on v6m
  and matches the DECISION single-writer discipline. If "lock-free"
  stays in the plan, this is the implementation it implies;
  producer/consumer cardinality is exactly one each per ring
  (foreground⇄USB task, foreground⇄UART task), overflow = drop+stall
  semantics already defined by the console contract.
- Audio handoff (`Acquisition` gate) is already single-writer-word +
  short sections (`vna-core/src/sweep/acquire.rs`); `IRQ_SUMS` is
  owned by the one non-reentrant DMA IRQ (`audio.rs:45`).
  Reset/generation races: `usb_generation` must remain a single
  aligned `AtomicU32` written only from the USB event path (today:
  C `_Atomic` relaxed, `board_glue.c:82`); `Cdc::reset` flushes must
  be ordered against in-flight task writes by the same generation
  check the retained queue code performs. Aliasing: `static mut
  IRQ_SUMS/REFERENCE` access patterns stay valid only because the
  IRQ is non-reentrant and publication is via the gate — keep that
  structure verbatim in the PAC driver.
- Exactly one `critical-section` provider may link
  (`cortex-m/critical-section-single-core`, as in the current
  workspace and the probe). On F303 that provider uses PRIMASK,
  which masks *audio too* (unlike ChibiOS BASEPRI lock at level 2,
  `DECISION.md:44`) — another reason masked sections need an
  explicit budget.

### 4.6 Combined MSP stack [source]+[unknown]

Today: PSP (thread) and MSP (exceptions) are separate reservations
with an exact static bound at `HEAD`: PSP 2,172/2,304 B (1,960 B
thread chain + 212 B interrupt allowance) and MSP 464/640 B
(`rust/checks/size/stack/h4.toml` header, 181 resolved sites);
linked-scenario paint maxima are lower (PSP ≈1,376 B observed in
this assessment's `instrument` run **[build]**) — a high-water mark,
not a bound. The proposed single MSP must contain, nested: deepest
foreground chain (1,960 B class) + TIM7 entry frame + executor poll
depth (USB `run()` + class + driver: **[unknown]**, the probe's
1,208 B is its *future*, not its stack) + audio IRQ above it
(snapshot copy uses a 192 B block buffer in the retained handler)
+ TIM2/USART frames + F303 FP stacking per level (basic frame 32 B,
extended FP frame +72 B when FPCA is set and the handler touches
FP state; lazy stacking still reserves the space). Note that `EXTI`
(prio 6) can itself be preempted by `TIM7` (4) → `Audio`/`USB` (3)
→ `TIM2`/`TIM4`/`USART1`/`ADC` (2), giving up to **4** nested
exception levels (`4×~104 B = 416 B` if FPCA is set). A plausible
worst case is 1,960 + ~400–700 poll + ~250 audio + ~416 frames ≈
**3,000–3,300 B [estimate]** — i.e. the plan's fixed 2,944 B sits
inside (or below) the uncertainty band with no demonstrated ≥128 B margin.
Summing the old reservations is a starting guess, not evidence.

There is no reason to accept that risk: after the CCM move the H4
has ≈6,100 B of main-SRAM margin (§3.4). Size `.stack` from a new
`bound.py` profile on the actual Embassy ELF (M2 for the poll chain,
M6 for the full graph), keep paint-at-`pre_init` + bottom-word guard
checks (paint only `__stack_base..SP-below-live-frame`; vector 0 =
`__stack_end__` as planned), and allocate what the bound requires +
≥256 B. Early-boot note: `pre_init` itself runs on this stack before
painting completes, and F072 DFU check in `pre_init` must not use
statics — both manageable, both must be written down.

### 4.7 DMA ownership [source]

Retained patterns are sound and must be carried over verbatim:

- **Audio:** C/Rust never hands the CPU a reference to live DMA
  memory; `vna_audio_copy` snapshots 48 words with HT/TC/`CNDTR`
  race detection and re-checks flags after the copy. The Embassy
  PAC driver must do the same in the DMA IRQ (buffer is a main-SRAM
  static `audio_dma[2][48]`, asserted aligned/in-`ram0` by
  `invariants.ld`). Circular DMA has no cancel path; RF recovery
  stops/reinits I2S+DMA as one unit.
- **SPI (LCD+SD shared):** `SourceLoan` drop-join waits
  `!CNDTR && !BSY && !RXNE` with bounded timeout, fault latch, CS
  discipline, and never clears DMA CH4 (audio) flags — on F072 the
  audio vector is shared (`DMA1_Channel4_5_6_7`) and the retained
  handler clears only CH4 bits (`board_glue.c:24`); SPI channels 2/3
  live on their own vector. The new driver must preserve the
  error-bit latching across the shared-vector boundary so SPI
  errors survive an interleaved audio IRQ until the join reads them.
- **CCM staging:** display cells are always main-SRAM workspace
  halves; arbitrary CCM TX sources take the CPU-prefix +
  `vna_spi_ccm_tail` bounce (`spi_bus.c:96`). With `GRAPH` in CCM,
  an accidental direct SPI send from `GRAPH` would silently take
  the slow CPU path instead of corrupting DMA — correct but must be
  caught by review, since it would also be slow.
- **Timeout/Drop:** the join is synchronous and panic-is-abort, so
  the only "DMA outlives borrow" hazard is a future async
  conversion (§4.3 prohibition) or a panic mid-transfer leaving DMA
  enabled until reset. DFU/reset paths must quiesce DMA1 channels
  2/3/4, SPI1/2, USB, TIM2/TIM7 before the ROM jump (plan M1 covers
  this for F303; F072 ROM entry from `pre_init` happens before any
  DMA starts).

---

## 5. Drivers, USB, verification, and what Embassy actually buys

Classification per peripheral against the *pinned* crates
(`embassy-stm32 0.6.0`, `stm32-metapac 21.0.0`) **[source]**:
**S** = supported directly, **A** = bounded adaptation/patch,
**C** = substantial custom implementation (transliteration of
existing logic counts as C but low-risk), **U** = unresolved.

| Peripheral / function | Class | Basis |
|---|---|---|
| Clocks/RCC (F303 72 MHz, USB 48 MHz; F072 48 MHz+HSI48) | A | `Config::rcc` covers PLLs; `I2C1SW=SYSCLK` and F303 `PRFTBE` need explicit PAC writes after init (plan's crate reading, plausible, unrun **[unknown]** until P3 init runs under Unicorn register checks) |
| Startup/vectors/linker/DFU | A | `cortex-m-rt` + custom `link.x`; F072 `pre_init` DFU check (magic word + PA2 with manual GPIOA clock-enable), F303 quiesce+ROM jump as in current glue |
| TIM2 time driver | C | §4.4. Stock `gp16` unusable (16-bit ARR, claims CCR1 for half-period) |
| USB low-level (endpoints, BTABLE) | S | `embassy_stm32::usb::Driver` for `usb` peripheral on both chips; F303 vector is shared `USB_LP_CAN_RX0` **[build]** |
| USB device + CDC-ACM (byte-exact) | A | §5.1 — patch `embassy-usb`, do *not* write a device layer |
| USART1 | S/A | `BufferedUart` works (probe); runtime `set_baud` divisor validation + flush semantics need glue code; dynamic BRR re-write is a PAC touch on the live peripheral (ownership: do it inside the board adapter, never concurrently with the task's reads) |
| I2S2 + DMA audio | C | §5.2 |
| I2C1 | C | Stock `I2c` has no dynamic `TIMINGR` switch and not the 4837afc semantics (20 ms unified deadline, in-place spurious-BERR clear per ES0204, error precedence, partial-RXNE preservation, `PE=0`+3-read reset). Transliterate `vna_i2c_transfer` to PAC; `h4_i2c.py` 20-case strict model is the acceptance test |
| SPI1 + DMA (LCD/SD) | C (recommended) | Keep polled PAC DMA join semantics (§4.7). Stock async SPI is usable only with DMA-priority reconfiguration and a `block_on` discipline that reopens cancellation questions for zero benefit |
| ADC + watchdog + TIM3 | C | `adc/f3.rs` lacks AWD1-on-ADC2 with `TIM3_TRGO EXT4`; VBAT 5 s cache/`VREFINT_CAL`/`<100→None` and F072 AWD pause-restart are app semantics anyway. PAC transliteration of `adc_v1/v3.c` |
| DAC backlight (H4) | S | `DacChannel` CH2 suffices; 12-bit masking stays in adapter |
| GPIO / EXTI | S/A | `Flex/Output` + PAC EXTI latch into the existing 4-entry timestamp ring (Embassy `ExtiInput` wakers are the wrong shape for a synchronous foreground; use raw EXTI IRQ → ring, prio 6 on F303 as today) |
| RTC + backup | C (light) | LSE auto-select with LSI fallback, BCD, `BKP0R..4R`, 512 Hz COE, `TR`-before-`DR` read — transliterate `rtc_v2.c` behaviour via PAC; `embassy_stm32::rtc` does not cover the fallback/BKP contract as used |
| Internal flash program | A | PAC `FLASH` halfword program with erased-check + identical-skip (F072 `!=0` quirk) + readback; do not use a HAL erase-before-write API |
| SD + FatFs | S (unchanged) | `vna-sd` over new `Spi1Dma`; `vna-fatfs` keeps compiling C FatFs (§1.4). Write path is required on H4 (exFAT+LFN writable); no Rust replacement exists |

Errata/init-order items that affect the verdict if mishandled:
F303 flash `PRFTBE` + wait states at 72 MHz before PLL switchover;
`load_config` must complete before USB/ADC start (today guaranteed by
`.init_array` ordering, `instrument.rs:133` — in the Embassy design:
run it first in `main`, before `embassy_stm32::init` consumers start);
F303 USB `PA12` disconnect sequencing (100 ms low) happens *before*
`Driver::new` consumes the pin, so the pin must be driven as GPIO
first and handed over — order matters and is testable offline only
as register-sequence checks.

### 5.1 USB: patch, don't rebuild [source]

Required wire identity is fixed by `usbcfg.c:39` (device) and
`:63` (67 B configuration): VID/PID `0483:5740`, `bcdUSB 0x0110`,
class `0x02` non-IAD, `0xC0`/500 mA, Header + **Call Management** +
ACM + Union functional descriptors, interrupt EP `0x82` (8 B/255),
bulk EPs `0x01`/`0x81` (64 B), product/manufacturer strings, `"400"`
fallback serial and 12-char UID serial under `VNA_MODE_USB_UID`.

What a custom layer over `embassy-usb-driver 0.2.2` actually entails:
that crate is 485 lines of traits (`Driver`/`Bus`/`ControlPipe`/
`EndpointIn/Out`). Everything else in `embassy-usb` — `UsbDevice::run()`
setup-packet state machine (SET_ADDRESS timing, GET_DESCRIPTOR
chunking incl. short-packet termination, SET/GET_CONFIGURATION,
SET_INTERFACE, stall/recovery, suspend/resume/reset signalling,
remote-wakeup bookkeeping), descriptor writers, string handling,
class request dispatch (SET/GET_LINE_CODING, SET_CONTROL_LINE_STATE,
SEND_BREAK semantics), and endpoint backpressure — is ≈1,900 lines
in the stock crate and would be re-implemented at 800–1,500 lines
plus a test suite that this project cannot run against real hosts
until hardware exists. That is the single largest avoidable risk in
the plan.

The patch alternative, verified against `embassy-usb 0.6.0` sources:

1. `builder.rs:14` `UsbVersion` is a `#[non_exhaustive]` enum cast
   to `u16` in `descriptor.rs:328` — add `OneOne = 0x0110`, and gate
   `descriptor_type::BOS` in `lib.rs:723` to return `Rejected` (STALL)
   when `bcd_usb < 0x0201` (stock `Builder::new()` at `builder.rs:198,220`
   unconditionally writes a 5 B BOS header — requiring a ≥5 B `bos_desc`
   buffer — and `lib.rs:723` unconditionally returns `Accepted`).
2. `class/cdc_acm.rs:250` — insert one `alt.descriptor(CS_INTERFACE,
   [CDC_TYPE_CALL_MANAGEMENT, 0x00, data_if])` for the missing 5 B.
3. Endpoint numbers: `InterfaceAltBuilder::endpoint_*` already take
   `Option<EndpointAddress>` (`builder.rs:542`) and
   `embassy-stm32` `alloc_endpoint` honours explicit addresses —
   expose explicit endpoint selection in `CdcAcmClass` (`cdc_acm.rs:281-288`
   currently hardcodes `None`) and pass `Some(0x82)` for comm,
   `Some(0x01/0x81)` for bulk.

Maintain as a `[patch.crates-io]` vendored copy or git fork pinned in
`Cargo.lock`; upstream the `UsbVersion` variant (it is a generally
useful addition). Host-side byte-audit (P1) can compare emitted
descriptor bytes against `usbcfg.c` arrays without hardware.
Remaining honest caveat: byte-exact descriptors have never been
proven *necessary* for host compatibility (Linux `cdc_acm`, Windows
`usbser`, and NanoVNA host tools bind by class/VID-PID); DECISION
kept them because retaining `usbcfg.c` was free. Keeping the
requirement now costs a small fork — acceptable. Relaxing it (§8)
would let stock `embassy-usb` ship unchanged and is also defensible;
what is not defensible is paying a whole device layer for it.

`Cdc::reset(enabled)` (ring flush without dropping enumeration) maps
to ring-side state + generation counter, not USB re-enumeration, in
both designs; the 100 ms stall contract lives in the foreground
writer (§4.3). Suspend/resume/reset must bump `usb_generation`
exactly as `vna_usb_event` does today.

### 5.2 I2S, and why custom is right there [source]

F303: metapac maps `SPI2` to `spi_v3.rs` (no `I2SCFGR/I2SPR`), so
register access is raw pointer writes at `+0x1C/+0x20` — annoying
but exactly what `i2s.c` does in C. F072: `spi_v3_i2s.rs` has the
registers and `embassy_stm32::i2s` compiles, *but* (a) its API is
async double-buffered streaming around a `Spi` object, not a
circular HT/TC IRQ feeding a lock-step gate — adapting the
acquisition to it changes block/sample association risks for no
benefit; (b) its `Standard::PcmShortSync` writes `PCMSYNC=SHORT(0)`
while proven C writes the PCMSYNC bit set (effective `0x0DB0`) beside
a "short sync" comment — following the comment through the HAL would
silently change the wire format against the TLV320AIC3204's DSP mode.
Preserve raw `0x0DB0` on both chips; resolve the sync question only
with a scope/logic capture at bench time (M8 list). Channel/phase
association (which slot is S11 vs S21) depends on that bit and on
DMA start alignment — an instrument-level property no offline test
can sign off.

### 5.3 Verification: what is proven, what is intercepted, what is missing [source]

The existing infrastructure is unusually strong for the *portable
core* and mostly honest about its limits. The Embassy migration,
however, replaces precisely the intercepted layer:

- `rust/checks/boot.py` starts at the real reset vector but fakes
  RCC/RTC/ADC readiness, intercepts `chThdSleep` (time jump, `PC=LR`),
  and wholly replaces `vna_stream_read/write` in the plain console
  test.
- `transport.py` runs real queue code via direct `emu_start(symbol)`
  calls with preloaded state and forged `MSG_TIMEOUT`.
- `boundary.py` drives cases by writing `E5_COMMAND` to RAM and
  calling `vna_spi_wait`/`vna_dfu` directly; its clock advances a
  scripted 257 ticks per read.
- `instrument_stack.py` is the strongest check (linked instrument,
  real console handlers, whole scenarios) yet intercepts
  `vna_stream_*`/`vna_cdc_connected`, forges wait timeouts, delivers
  "interrupts" as direct calls on a reset MSP, and synthesises audio
  tones into `audio_dma`. It proves application behaviour, not USB,
  NVIC, or DMA timing.
- `h4_i2c.py` is a strict register-model test of the real transfer
  function — excellent for a PAC transliteration — but its clock is
  a poll count, so the 20 ms deadline is a budget, not elapsed time.
- `tests/host-sim` runs real `vna-app` on the host against device
  models with virtual time; no target or Embassy code executes.
- `tests/target-emu` default mode executes a marshalling shim, not
  linked firmware bytes; `--linked-elf` mode is documented as not
  citable for `MATRIX.md` cells. The plan cites it at M8 as if it were.
- `rust/run check` (matrix + source-guard + host tests + size probes
  + sizes + instrument-images) omits `boot`, `transport`,
  `boundary`, `stack`, `negative`, and `h4_i2c.py` entirely;
  "passes end-to-end" in M0/M7/M8 overstates that gate.
- Analysis links are well-labelled in code (`h-analysis-link`
  refuses non-temp output, 128 KiB flash window), and
  `instrument-images` first requires the production F072 link to
  fail — good hygiene. Weakness is reporting: `size-report` prints
  no package/features/linker provenance, so plain/probe/headless/
  analysis numbers can enter a milestone record unmarked.

Instrument-level preservation risks specific to this migration:
sample/channel association and phase (I2S, §5.2), settling delays
spent inside acquisition waits (must elapse identically when the
wait becomes a TIM2 WFI loop), DSP arithmetic (unchanged code +
unchanged arithmetic runtime on F303; on F072 the libgcc/builtins
choice changes float timing *and* stack, E1 table), calibration
application and saved-data byte compatibility (addresses unchanged,
§3.1; config `config` alias to `T13_APP+CONFIG_OFFSET` must be
re-established in the new linker script and asserted), sweep outputs
and host protocols (console framing/wire contract unchanged above
the ring seam). Numerical tolerances: keep the existing policy —
exact where derivable (integer sums, storage bytes), derived bounds
vs a high-precision reference for float chains (`VERIFICATION.md`);
do not regenerate any fixture from Embassy output. Known C defects
stay classified in `COMPAT.md` rather than being preserved by
accident through transliteration.

What offline work can and cannot establish: **can** — fit (flash/
SRAM/stack bounds on linked ELFs), descriptor bytes, driver register
sequences against strict models, whole-application behaviour
scenarios, wraparound properties of the time driver, DMA buffer
placement assertions. **cannot** — real interrupt latency and
missed-half behaviour (needs DWT on F303 / TIM2-stamped trace on
F072 under concurrent USB+SD+display load), USB enumeration and
stall recovery against real hosts, I2S/I2C electrical waveforms,
RF accuracy/OSLT, flash-erase stall interactions, CCM behaviour on
silicon. Hardware absence leaves those conclusions open; it does not
block the offline programme, but it must block backend retirement.

No new simulator is recommended. One targeted addition is justified:
an endpoint-level USB model (or host-side descriptor/pipe test
against the emulator) so at least one USB path runs
un-intercepted — today every USB byte in every check is forged at
the queue seam.

### 5.4 What Embassy buys after the customs are counted [estimate]

Stock-Embassy share of the final board layer: RCC/init scaffolding,
GPIO, `BufferedUart`, USB low-level driver, (patched) USB device +
CDC class, executor + sync primitives, DAC channel — roughly a
third of board-layer lines. Custom/owned-forever share: TIM2 time
driver, I2S, I2C, SPI join, ADC/AWD, RTC, flash, DFU, linker/startup
details, `embassy-usb` patch. Embassy's real contribution is the
USB stack and a maintained HAL/executor ecosystem; its cost is
17,872 B for the transport slice (vs ≈8,560 B for the comparable
retained-C subset) and the async machinery that the foreground then
has to be carefully fenced off from (§4).

Credible alternatives against the §1.4 requirement:

| Option | Removes ChibiOS | Removes C board code | Main cost / risk |
|---|---|---|---|
| Embassy as planned (custom USB layer) | yes | yes | +800–1,500 unneeded lines; reject this component |
| **Embassy + patched `embassy-usb` (recommended)** | yes | yes | small fork to rebase on version bumps; custom TIM2/drivers as above |
| Pure-Rust sync board crate, no executor (cortex-m-rt + metapac, IRQ rings like ChibiOS queues, `usb-device`/`stm32-usbd`-class stack) | yes | yes | custom USB device problem returns in another form; historical F072 pure-Rust boot link measured 19,496 B (`E1-size.md:244`) so size is plausible, but USB byte-exactness and stack maintenance are unproven; loses Embassy ecosystem — worth a P1-style spike only if Embassy is not itself a requirement |
| Keep retained backend (DECISION rev5) | **no** | no | zero technical risk, fails the stated goal; remains the correct fallback until M8 hardware pass |

Long-term maintenance under the recommended option increases in one
place (owned PAC drivers + time driver + usb patch) and decreases in
another (no ChibiOS tree, no GCC-8-era board C, one language).
Net: roughly neutral-to-positive *if* the project wants to develop
the board layer further; purely as a like-for-like replacement it is
a cost, and the retained firmware's offline verification suite must
be re-pointed hook-by-hook (§5.3) — budget that work explicitly.

---

## 6. Ranked findings and required plan changes

Severity is by effect on the decision. Efforts are rough focused
engineering time (one experienced agent/engineer with this repo's
review discipline; calendar time with review latency is longer).

| # | Sev / target | Finding and concrete failure mechanism | Smallest corrective action | Verification |
|---|---|---|---|---|
| F1 | Blocker / H | Full F072 instrument cannot fit under any runtime: overflow 28,716 B **[build]**; Embassy slice alone 17,912 B exceeds gross removable board layer | Record stop at M0; remove full-image F072 exits from M1–M6; keep C production | Link error already reproduced; M5/M6 wording audit |
| F2 | Blocker / all | M7 retires the only offline-green backend *before* M8 hardware qualification, and hardware is absent+unauthorized. If bench then fails (e.g. I2S sync), there is no buildable fallback in-tree | Move retirement to after M8 bench pass (or a new M9). Keep retained backend building on every commit until then | `rust/run check` green for both backends through M8 |
| F3 | Blocker (spec) / all | Custom TIM2 driver as written returns wrapping time to Embassy: at ≈11.9 h uptime `now()` goes backwards; timers fire a period late/immediately; a past-armed CCR compare sleeps a period | **Preferred on H4:** use stock `embassy-stm32` `time-driver-tim4` on H4's unused `TIM4` (`NANOVNA_STM32_F303/mcuconf.h:163`, zero extra flash over E-B), leaving `TIM2` untouched for 32-bit `Monotonic` + `CCR2` WFI wake. Otherwise (or on `TIM4`-less targets) specify period extension + coherent read + distant-alarm rule (§4.4) | H4: `TIM4` IRQ priority + `TIM2` `TIMER+0x24` boot check; if custom `TIM2` is used, P2 wraparound tests |
| F4 | High / H4 | Resource truth arrives at M6. Probe contradicts the 8–12 KiB claim (slice = 17,872 B); candidate may land at ≈136,000 B, consuming the corrected 10 KiB reserve. Five milestones could be built on a layout that then fails | Insert P3 full-board slice link as M0/M1 gate with `size-report` provenance line; fix M6 gate to ≤135,168 B (or restate reserve) | P3 linked ELF with real `vna-app` + driver-shaped board impls |
| F5 | High / all | Custom USB device layer re-implements `embassy-usb`'s control state machine (≈800–1,500 lines) for three descriptor bytes' worth of difference | Patch `embassy-usb` (§5.1) behind `[patch]`; delete custom-layer scope from M2 | P1 host descriptor byte-audit vs `usbcfg.c` arrays |
| F6 | High / all | Priority table is aspirational: Embassy enables IRQs at reset priority 0 unless explicitly set; async DMA defaults to P0. As-built system could run TIM7/USB/DMA *above* audio, inverting §4.2 | M1/M4 text: explicit `set_priority` for every IRQ before enable; `bdma_interrupt_priority` set + CH2/3 masked for polled SPI | Unicorn NVIC-priority assertion in boot check; review gate |
| F7 | High / H4 | Single-stack size fixed at 2,944 B without a bound; plausible worst case 3,000–3,300 B **[estimate]** (up to 4 nested IRQ levels) exceeds it; downward overflow below `0x2000_0000` traps immediately with a BusFault/HardFault at `0x1FFF_FFFC` (safe against silent `.data`/`.bss` corruption, but crashes the instrument) | Size `.stack` from new `bound.py` profile (P4) + ≥256 B; spend CCM-freed SRAM; keep paint+guard | Static bound on release ELF + scenario paint maxima, distinct lines |
| F8 | High / all | Verification exits overstate intercepted checks; `rust/run check` omits five checks; M3 claims a µs timing result from an emulator with no timing model | Split exits into production-path vs direct-call; add missing checks to `check` verb; reword M3 to instruction counts; add one un-intercepted USB path | Harness diff review; frozen cycle model per `VERIFICATION.md §3.6` |
| F9 | Medium / all | "Lock-free" rings on v6m are PRIMASK sections with copies inside; F303 critical sections also mask audio (vs BASEPRI today) | State masked-time budget (copy ≤128 B per section); prefer load/store SPSC rings; measure max mask on hardware | P5 offline accounting; bench trace at M8 |
| F10 | Medium / all | Foreground delay/ring-wait mechanism unstated; wrong form (masked spin, `block_on`) deadlocks or starves TIM7 (§4.3 interleavings) | One paragraph in M1/M2 defining TIM2-deadline waits, interrupts-on, start-order (TIM2+TIM7 before `boot()`) | Stalled-host full-ring scenario in adapted transport/instrument checks |
| F11 | Medium / H4 | `GRAPH` leaves 130 B CCM; plan sizes quoted to ±2 B in three places and `MEASUREMENTS`/console correctly stay out, but no assertion plan exists for "DMA symbol in CCM" negative case | Linker asserts: `.ccmram` contains exactly `GRAPH`; negative storage-boundary case with a DMA buffer forced into CCM must fail | M1 linker tests (extend `storage-boundary`) |
| F12 | Medium / all | Stale plan facts: H4 124,252 B (C1), "135 KiB/10 KiB" (C5), 16 vs 24 scenarios, M0 already-landed work, "4 ms PLL", F072 I2S support statement | M0 text refresh pinned to `HEAD` numbers; `size-report` prints config provenance | Doc diff vs reproduced numbers in §3.1 |
| F13 | Low / all | F303 USB vector is shared `USB_LP_CAN_RX0`; F072 TIM7 shares priority 3 with USB (mutual one-poll delays); DAC uses `TIM6_DAC` (plan correctly avoids TIM6) | Note in M1/M2: keep CAN clock off; bound one TIM7 poll to one packet | Scenario: USB traffic during acquisition (exists as `queue-full` for retained board; port it) |

### 6.1 Revised milestone shape (only changes supported above)

- **M0′ (new content):** re-pin all numbers to `HEAD`; record F1
  (F072 full = stop, C stays production); add Embassy deps + vendored
  `embassy-usb` patch; run probes P1–P3 below (§7) as *exit gates*;
  write DECISION revision 6 (supersede rev5 board-layer deferral
  with explicit owner acceptance, §8 Q1); create the parallel board
  package split so Embassy and retained entrypoints coexist (today
  both boards are a single `[[bin]]` at `../retained.rs` and
  `.cargo/config.toml` hard-codes `retained-lld` — the split is a
  prerequisite, not an M1 detail). Do not redo landed
  `H4-DMA-recovery`/`H4-stack-current`; gate on their suites staying
  green.
- **M1:** as planned, plus: TIM2 driver per §4.4, explicit priority
  programming (F6), `GRAPH`/CCM linker work with negative tests
  (F11), `config` alias assertion, stack section sized by formula
  (value fixed at P4, not in §3.1 text).
- **M2:** patched-`embassy-usb` CDC-ACM (not custom layer); ring
  design per §4.3/§4.5; stalled-host test; TIM7 poll budget.
  F072 participation reduced to *compile-only* for shared code
  unless §8 Q3 selects the headless vehicle.
- **M3–M5:** as planned (PAC transliterations), exits reworded per
  F8; M4 decides polled-PAC SPI explicitly (F6/C17).
- **M6:** gates as planned but now confirmatory, not exploratory:
  flash ≤135,168 B for a true 10 KiB reserve (or owner-approved
  smaller reserve stated in bytes), stack bound F7, 24 linked
  scenarios on the Embassy ELF (H side still analysis-link, still
  behaviour-only evidence).
- **M7′:** documentation/matrix updates and default-flip for
  *offline* builds only. **No deletion** of `rust/backend/`.
- **M8:** hardware qualification as planned (needs board + auth).
  **Backend retirement is the last commit after M8 passes**, with
  the retained backend's final green commit tagged as the fallback.

Effort, recommended shape **[estimate]**: probes P1–P4 ≈ 1–2 weeks;
M1 ≈ 1 week; M2 ≈ 1 week (patch saves ≈1–2 weeks vs custom layer);
M3 ≈ 1 week; M4 ≈ 1–1.5 weeks; M5 ≈ 0.5 week; M6 + harness re-pointing
≈ 1.5–3 weeks (the hidden bulk: boot/transport/boundary/stack/
instrument hooks, `bound.py` profile, matrix/docs); M7′/docs ≈
0.5 week. Total ≈ **7–12 focused weeks** to offline-complete H4,
excluding review latency and all hardware time. Dual-target
full-image F072 work removed saves roughly a quarter of the plan's
implied M1–M5 test surface.

---

## 7. Minimal experiment plan

Ordered by decision value. Completed work first; everything labelled
**remaining** is unexecuted, with exact-enough reproduction notes.
All probes extend existing facilities (`rust/run`, `size-report`,
Unicorn checks) and live in scratch dirs or isolated worktrees —
never as production defaults.

### Completed in this assessment

- **E-A — Baseline reproduction.** Host tests + 24 linked scenarios
  green; H4 instrument 127,448 B / 836 B SRAM-free; F072 overflow
  28,716 B; headless 27,160 B (§3.1). *Proves:* the §1 starting
  numbers. *Does not prove:* anything about Embassy.
- **E-B — Embassy transport slice, both targets.** 17,872 B (F303) /
  17,912 B (F072); futures 1,208 B (USB) + 208 B (UART) (§3.3,
  Appendix A). *Proves:* pinned dependency graph builds together
  for both chips incl. v6m executor state selection; falsifies the
  8–12 KiB claim for executor+USB+UART+timer. *Does not prove:*
  full-instrument fit, any driver behaviour, descriptor exactness
  (stock descriptors were used), clock correctness (default RCC).
- **E-C — Pinned-crate source verification.** `gp16` 16-bit ARR,
  `Driver::now` u64 contract, `UsbVersion` limits, CDC descriptor
  composition, explicit endpoint allocation, `spi_v3` vs
  `spi_v3_i2s`, DMA priority default P0, executor v6m state file.
  *Proves:* rows C9–C17 premises. *Does not prove:* running
  behaviour of any of it.

### Remaining, in order

**P1 — USB descriptor patch proof (highest value per hour).**
Claim: three small edits make `embassy-usb 0.6.0` emit byte-exact
`usbcfg.c` descriptors. Setup: scratch copy of the crate from
`~/.cargo/registry`, edits per §5.1; host test driving `Builder`
with a dummy `Driver` recording endpoint allocations, emitting the
device + configuration descriptor bytes for both serial modes
(`"400"`, UID-derived). Pass: byte equality with the `usbcfg.c`
arrays (device 18 B, config 67 B) and endpoint addresses
`0x01/0x81/0x82`. Fail ⇒ custom class (not device layer) needed;
scope grows by days, not weeks. Effort: 0.5–1 d. Proves F5's fix;
proves nothing about enumeration on a real host.

**P2 — Custom TIM2 driver against fake registers (eliminated on H4 if `time-driver-tim4` is adopted).**
On STM32F303xC (`H4`), `TIM4` is completely unused (`NANOVNA_STM32_F303/mcuconf.h:163`) and `embassy-stm32 0.6.0` ships `feature = "time-driver-tim4"` (`Cargo.toml:3155`), which provides stock `u64` Embassy time at zero extra flash over E-B while leaving `TIM2` 100% untouched for NanoVNA's 32-bit `Monotonic` + `CCR2` WFI wake (and Unicorn `TIMER+0x24` hooks). P2 is only needed if a `TIM4`-less target (e.g. deferred F072 headless without `time-driver-tim15`/`tim1`) or a single-timer `TIM2` driver is chosen.
Claim (if custom `TIM2` is used): §4.4 design satisfies the 0.2.3 contract. Setup: host unit
tests with a scripted TIM2 register model (CNT/CCR/SR as cells):
wrap between period and CNT reads (both orders), UIF pending during
PRIMASK, overdue `schedule_wake`, alarm at `u64::MAX`, alarm
>11.9 h out, back-to-back alarms across a wrap, CCR2 arm racing a
CCR1 expiry. Pass: `now()` never decreases over randomised
interleavings; every wake fires at or after its tick, none a period
late. Effort: 2–4 d incl. driver skeleton reusable in M1.

**P3 — Full-board slice link (the M6 gate, moved to M0).**
Claim: H4 Embassy candidate fits flash/SRAM with stated reserve.
Setup: E-B probe + real `vna-app --features instrument` object
graph linked against board adapters that implement every `vna-hal`
trait with *real call shapes and buffer sizes* (PAC register touches
included, return-default bodies where behaviour is irrelevant to
size), plan linker layout (`.ccmram` GRAPH, bottom `.stack`,
patched flash windows), patched USB from P1, custom TIM2 from P2.
Commands mirror §3.1 (`cargo build --locked --release` + updated
`size-report` printing provenance). Pass: flash ≤135,168 B,
main-SRAM margin ≥2,048 B after stack allowance, CCM exactly
`GRAPH`, all `invariants.ld`-style asserts hold. Fail >145,408 B ⇒
H4 verdict flips to stop/defer; fail only the reserve ⇒ owner
decision on reserve size with real numbers. Effort: 3–6 d.
Proves fit only; driver bodies are still stubs for behaviour.

**P4 — Stack bound for the single-MSP design.**
Claim: §4.6 worst case fits the allocated `.stack` with ≥256 B.
Setup: adapt `rust/checks/size/stack/bound.py` profile to the P3
ELF (roots: Reset, TIM7, DMA audio, TIM2, USB, USART, ADC, EXTI;
resolve executor poll call graph), plus Unicorn paint runs of the
deepest scenarios with a directly-invoked TIM7 poll nested at the
deepest foreground point. Pass: static bound + max nested frames
≤ `.stack` − 256 B. Effort: 1–3 d. Fail ⇒ grow `.stack` from SRAM
margin (cheap, §3.4) and re-run P3 accounting.

**P5 — Audio-path cost accounting (offline half of E2).**
Claim: full IRQ path meets 150 µs (F072, if pursued) and has ≥60 µs
slack to 250 µs on F303. Setup: freeze the cycle model
(`VERIFICATION.md §3.6` requirement), Unicorn instruction counts of
the complete future handler shape (copy+gate+DSP+entry) on both
targets from P3-shaped code, plus a masked-section census
(grep+bound the longest critical sections incl. sync-primitive
copies). Pass: modeled processing + max latency terms (§4.2) ≤
200 µs. Effort: 1–2 d. Explicitly does **not** prove hardware
timing; the µs claim stays hardware-gated (DWT/trace at M8).

**P6 — CCM/linker negative tests.**
Claim: §3.4 placement rules are enforced, not intended. Setup:
M1 linker in the P3 tree; cases: oversized image crossing
`0x08023800` fails; DMA buffer symbol forced into `.ccmram` fails;
`GRAPH` alone in `.ccmram` passes and reads zero after `pre_init`
under Unicorn boot. Pass: 3/3. Effort: 0.5 d (extends
`storage-boundary`).

**P7 — (Only if §8 Q3 selects it) Embassy headless F072 size.**
Reuse P3 method with `--features headless` scope on thumbv6m;
pass ≤98,304 B with ≥5 KiB spare and SRAM within 16,368 B.
Effort: 1–2 d after P3 exists.

**Hardware-gated (cannot run now; list is the M8 minimum):**
DFU round-trip; USB enumeration on Linux+Windows hosts incl.
stalled-reader and reconfiguration cases; I2S waveform capture
resolving `PCMSYNC` and S11/S21 association; I2C timing capture;
audio DWT/trace latency + missed-halves over ≥100 k blocks under
USB+SD+display load; stack paint after soak; save-while-sweeping
flash-stall behaviour; OSLT sweep accuracy vs C firmware; CCM
write/readback; picture-viewer 10-minute idle.

---

## 8. Owner decisions

Only genuine scope/requirement choices; each with a recommendation.

- **Q1 — Supersede DECISION rev5's deferral now?** Rev5 reopened
  pure-Rust boards only with board + flash authorization +
  instruments present. None is present. *Recommended:* yes,
  supersede explicitly (revision 6) **iff** F2 is accepted
  (retained backend ships until M8 bench passes). Consequence of
  no: stop the Embassy programme until hardware exists; the
  retained Rust H4 firmware remains the deliverable.
- **Q2 — USB byte-exactness: keep or relax?** Keeping it costs a
  3-edit `embassy-usb` fork (P1). Relaxing to stock descriptors
  (`bcdUSB 0x0200`, 62 B config, swapped EP numbers) would almost
  certainly still enumerate everywhere, but that is unproven
  against the installed host-tool base and irreversible once
  units ship. *Recommended:* keep byte-exact via the patch;
  revisit only if upstreaming/rebasing becomes painful.
- **Q3 — F072 scope.** Full standalone Rust F072 is stopped (F1) —
  confirm C remains production indefinitely. Separately: is the
  landed headless F072 worth an Embassy variant as a proving
  vehicle on the one physical unit? *Recommended:* no for now;
  it proves Embassy plumbing, not the H4 instrument, and still
  needs Rust flash authorization. Revisit if H4 hardware slips
  indefinitely.
- **Q4 — C FatFs + GCC 8 toolchain remain in the build forever?**
  The Embassy port does not remove the last C. *Recommended:*
  accept and document ("ChibiOS-free", not "C-free"); a Rust
  exFAT-with-write project is a separate, larger decision that
  should not gate this port.
- **Q5 — Flash reserve on H4.** After P3 gives a real number,
  confirm the required reserve in bytes (plan's intent seems to
  be 10 KiB ⇒ cap 135,168 B). *Recommended:* hold 10 KiB; if P3
  lands at 136–140 kB, shrink by driver choices (PAC over stock
  modules) before shrinking the reserve.

Not owner decisions (engineering, already answered above):
custom USB device layer (no, F5); all-async core rewrite (no);
F072 full-image heroics — slot-count reduction, external flash —
(no; those change the product and the saved-data contract);
retiring the backend before hardware (no, F2).

---

## 9. Recommendation

**Do next (in order):** (1) Owner answers Q1–Q3. (2) M0′: re-pin
numbers, record the F072 stop, land dependency pins + `embassy-usb`
patch, run P1 and P2. (3) P3 (+P4/P6) as the go/no-go gate for the
H4 migration proper. (4) Only then M1–M6 in the §6.1 shape, with
the retained backend green on every commit.

**Wait:** all driver milestones until P3 passes; backend deletion
until after M8 hardware qualification; any F072 full-image work
permanently; any fixture regeneration or saved-data layout change.

**What would change this conclusion:** P3 linking above 145,408 B
(or above 135,168 B with no credible shrink path) flips H4 to
defer/stop; P2 failing its wraparound properties with no TIM3
fallback flips the runtime design back to a non-Embassy board
crate; a bench capture showing the C `PCMSYNC` setting is *not*
what the codec uses would invalidate retained and Embassy audio
equally (and must be checked before either ships); owner refusal
on Q1 stops the programme at M0′ with the plan's remaining value
being documentation. Conversely, nothing found here suggests the
synchronous-core + Embassy-board architecture is wrong in
principle: the blockers are one arithmetic impossibility (F072
full), one missing design (TIM2 extension), one oversized custom
component (USB), and one ordering hazard (retirement before
hardware) — all fixable before code is committed to them.

---

## Appendix A: Reproduction

Checkout: `master@9ee62288`, clean. All commands from repo root
unless noted; `ARM_GCC_BIN=$HOME/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin`.

```sh
# Baselines (E-A)
BOOT_PYTHON=$HOME/.cache/nanovna-rust-feasibility/link-probe/venv/bin/python \
  ./rust/run test
BOOT_PYTHON=... ./rust/run instrument   # 24 linked scenarios, 108.1 s
export CARGO_TARGET_DIR=$HOME/.cache/build/nanovna-rust-port/NanoVNA-H/feasibility
(cd rust && cargo build --locked --release --target thumbv7em-none-eabihf \
  -p nanovna-h4 --features instrument)
rust/checks/size-report $CARGO_TARGET_DIR/thumbv7em-none-eabihf/release/nanovna-h4 \
  $ARM_GCC_BIN --map <firmware.map from same link>
# -> nanovna-h4: flash 127448 B; static SRAM 37176 B; PSP 2304; MSP 640; free 836
(cd rust && cargo build --locked --release --target thumbv6m-none-eabi \
  -p nanovna-h --features instrument)   # link error: overflowed by 28716 bytes
./rust/run build-headless                # via size-report: 27160 B
```

Embassy slice (E-B): scratch crate at
`~/.cache/build/embassy-probe-feas/` (`Cargo.toml` pins in §3
header, `rust-toolchain.toml` = repo's 1.99.1 with both targets,
`build.rs` emits `memory.x` per feature, `.cargo/config.toml`
adds `-Tlink.x`). One online `cargo fetch` was needed
(`embassy-time-queue-utils` missing from the pre-existing cache).

```sh
cd ~/.cache/build/embassy-probe-feas
cargo build --release --target thumbv7em-none-eabihf --features f303
cargo build --release --target thumbv6m-none-eabi   --features f072
$ARM_GCC_BIN/arm-none-eabi-size  target/<t>/release/embassy-probe
$ARM_GCC_BIN/arm-none-eabi-objcopy -O binary target/<t>/release/embassy-probe /tmp/p.bin
# F303: 17872 B (text 17788, data 80, bss 2100); F072: 17912 B
$ARM_GCC_BIN/arm-none-eabi-nm -S --size-sort target/<t>/release/embassy-probe | tail
# usb_task POOL 0x4b8 = 1208 B; uart_task POOL 0xd0 = 208 B
```

Probe shape: `embassy_stm32::init` (default RCC — clock
correctness *not* claimed), `InterruptExecutor` on `TIM7`
(`#[interrupt] fn TIM7` → `on_interrupt()`), `usb_task`
(`UsbDevice::run()` + `CdcAcmClass` read/write + `Timer`),
`uart_task` (`BufferedUart` read/write + `Pipe<128>` drain +
`Timer`), stock `time-driver-tim2`, static buffers 64/128 B,
foreground WFI loop with rooted work. Notable probe-era findings:
F303 USB binding requires `USB_LP_CAN_RX0`; executor 0.10 task
macro returns `Result<SpawnToken>`; no priority is set anywhere by
default (F6). Minor probe config caveats: `Cargo.toml` used
`edition = "2021"` and left the Embassy tick at the
`embassy-time-driver` no-feature fallback of 1,000,000 Hz
(`tick.rs` tail; correction in Rev 5 — an earlier edit of this
appendix misstated it as 32,768 Hz), and `usb_task` allocated
`config_desc: [u8; 256]` + `bos_desc: [u8; 64]` inside the future
(inflating the 1,208 B future by ≈236 B vs NanoVNA's 72 B config /
12 B BOS; `Builder::new` writes 5 B BOS header + 7 B USB 2.0 extension). None of these alters the ≈17.9 KiB flash conclusion. The
probe was not run on hardware or under emulation; it is a link/size
instrument only.

## Appendix B: Key sources

Plan and decisions: `docs/rust-port/EMBASSY-PORT-PLAN.md`,
`DECISION.md` (rev5), `BASELINE.md`, `E1-size.md`, `INDEX.md`,
`COMPAT.md`, `VERIFICATION.md`, `HARDWARE-HANDOFF.md`.
Current implementation: `rust/boards/retained.rs`,
`rust/boards/retained/{peripherals,spi}.rs`,
`rust/boards/nanovna-h/{instrument,audio,headless}.rs`,
`rust/backend/{board_glue.c,spi_bus.c,invariants.ld,retained-lld}`,
`rust/boards/build.rs`, `rust/crates/vna-hal/src/lib.rs`,
`vna-core/src/{plot/mod.rs,sweep/acquire.rs,console/wire.rs}`,
`vna-app/src/lib.rs`, `vna-fatfs/build.rs`.
C reference: `usbcfg.c`, `hardware.h`,
`NANOVNA_STM32_F072/{mcuconf.h,i2s.c,adc_v1.c,exti_v1.c,STM32F072xB.ld}`,
`NANOVNA_STM32_F303/{mcuconf.h,i2s.c,adc_v3.c,exti_v1.c,STM32F303xC.ld}`.
Pinned crates (cargo registry sources):
`embassy-time-driver-0.2.3/src/lib.rs`,
`embassy-stm32-0.6.0/src/{time_driver/gp16.rs,usb/usb.rs,i2s.rs,lib.rs}`,
`embassy-usb-0.6.0/src/{builder.rs,descriptor.rs,class/cdc_acm.rs,lib.rs}`,
`embassy-usb-driver-0.2.2/src/lib.rs`,
`embassy-executor-0.10.0/src/raw/{mod.rs,state_critical_section.rs}`,
`stm32-metapac-21.0.0/src/{chips/stm32f303cc,chips/stm32f072cb,peripherals/spi_v3.rs,peripherals/spi_v3_i2s.rs,peripherals/rcc_f3v1.rs}`.
Verification harnesses: `rust/checks/{boot.py,transport.py,boundary.py,stack.py,instrument_stack.py,h4_i2c.py,instrument-images,size-report,size/stack/h4.toml}`,
`rust/run`, `tests/{host-sim,target-emu,reference-c,reference-c-h4-4837afc}`.
