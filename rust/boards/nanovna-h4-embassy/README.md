# nanovna-h4-embassy — Embassy board package (offline H4 default since M7)

Status: offline-complete. The M7 flip made this package the offline
default H4 build and check target (`rust/run build-h4-embassy`, and
`rust/run check` now runs `check-embassy` after the retained gate),
so a fresh H4 build produces this ELF first. The retained `nanovna-h4`
entrypoint is untouched and stays the shipping fallback, because no
hardware result exists until M8 and backend deletion is M9 only.
The sections below keep the lane-by-lane build record (L3 to M6b);
the M7 record is at the end.

## Contents and provenance

| File | Role | Derived from |
|---|---|---|
| `link_f303.x` | Draft M1 linker script | `NANOVNA_STM32_F303/STM32F303xC.ld:20-38,92-95` as patched by `rust/boards/build.rs:124-176`; plan M1 |
| `invariants.ld` | Link-time layout asserts | `rust/backend/invariants.ld:2-11`, ported below |
| `src/lib.rs` | Layout-bearing statics only | `GRAPH` (`rust/boards/nanovna-h/instrument.rs:121`), `spi_buffer` (`rust/boards/retained.rs:104`), `audio_dma` (`rust/backend/board_glue.c:18`) |
| `build.rs` | Copies the scripts to `OUT_DIR`, adds `-L`; `-T` wiring switches on when `src/main.rs` exists | cortex-m-rt convention; retained forces at `rust/boards/build.rs:194-208` |

## Linker layout vs the retained patched script

Memory windows are identical in effect:

- `flash0`: retained `142k @ 0x08000000` (`STM32F303xC.ld:22`) is
  145,408 B; the draft writes `len = 145408`.
- `flash7`: retained `0x0801C800` (`STM32F303xC.ld:29`) is rewritten to
  `0x08023800` by `rust/boards/build.rs:137`; the draft starts there.
  Both give saved data `0x08023800..0x08040000` (7×16 KiB + 2 KiB config,
  `hardware.h:191,208-213`). There is no extra "gap" (FEASIBILITY C8).
- `ram0`: retained `40k` is shortened to `0x9ffc` by
  `rust/boards/build.rs:130` to exclude the DFU word at `0x20009FFC`;
  the draft uses `0x9ffc` directly.
- `ram4`: `8k @ 0x10000000` unchanged (`STM32F303xC.ld:34`).

Invariant diff, line by line (`rust/backend/invariants.ld` → this dir):

| Retained line | Draft | Change |
|---|---|---|
| 2 flash windows contiguous | same | none |
| 3 `.data` LMA ≤ saved data | same | none — this is P6 case (a) |
| 4 `__ram0_free__` below DFU | same | symbol now defined in `link_f303.x` after `.uninit` instead of ChibiOS `rules_data.ld` |
| 5–6 `spi_buffer` aligned, in DMA SRAM | same | none — fires in P6 case (b) |
| 8 `audio_dma` aligned, in main SRAM | same | none |
| 9–11 SPI staging bytes in main SRAM | same | none |
| 7 `__vna_runtime_selected` must exist | **inverted**: must NOT exist | the wrapper defines it only for retained links (`rust/backend/retained-lld:23-24`); its presence here means a retained object reached the Embassy link |
| — | `.ccmram` GRAPH-only, `GRAPH` first and 8,062 B inside `ram4` | new; exact because the `.ccmram*` capture rejects other sections **and** the raw `.ccmram.graph` span must equal 8,062 B, so a rogue symbol inside GRAPH's own section also fails — P6 cases (b),(c),(d) |
| — | `__stack_base__ == ORIGIN(ram0)`, stack non-empty, end 8-aligned | new; replaces ChibiOS `.mstack`/`.pstack` (NOLOAD-patched at `rust/boards/build.rs:166-174`) with one `.stack` |
| — | `config`, if defined, in main SRAM (116 B) | partial, see below |

Retained behaviour **not reproduced**, and where it must come back:

1. `config == T13_APP + AppState::CONFIG_OFFSET` cannot be a linker
   assert: `T13_APP` is a mangled Rust static. The retained build never
   asserted it in the linker either; it is an assembler `.set` in
   `rust/boards/nanovna-h/instrument.rs:127` over the const at
   `rust/crates/vna-core/src/app/mod.rs:136`. The Embassy board crate
   must repeat that `.set` (M6 wiring, plan §3.1 table). The draft only
   checks a defined `config` lands in main SRAM.
2. Separate MSP/PSP stacks, heap section and ChibiOS RAM-init tables
   are gone by design (single-MSP, plan §3.1). `size-report` still reads
   `__process_stack_*`/`__main_stack_*` (`rust/checks/size-report:105-106`),
   so the draft aliases them (PSP = 0) until L1/L9 teach it
   `__stack_base__`/`__stack_end__` plus provenance.
3. Entry is still ChibiOS `Reset_Handler` with `--wrap=Vector78`
   (`rust/boards/build.rs:178-183`) in the retained build. Here the
   section names were verified against the pinned cortex-m-rt 0.7.7
   `link.x.in` by L4/M1 (the draft lacked KEEP on the exceptions
   block, hiding missing exception aliases behind `--gc-sections`,
   plus the `.Reset`/`.HardFault` placement; all fixed in
   `link_f303.x`), and the stackless assembly `__pre_init` in
   `src/lib.rs` paints the stack and zeroes CCM. The FEASIBILITY P6
   clause "GRAPH reads zero after pre_init" is now covered by
   `checks/boot.py --embassy` (CCM zeroed from a nonzero seed).
4. `.stack` size is the 4 KiB placeholder from plan §3.3
   (`PROVIDE(__stack_size__ = 0x1000)`), not the P4 `bound.py` result.
5. The F072-only A24 budget assert (`rust/boards/build.rs:157`) has no
   H4 counterpart, correctly.

## Parallel split: plan of record

Problem: `rust/.cargo/config.toml:5-7` hard-codes
`linker = "backend/retained-lld"` for `thumbv7em-none-eabihf`, but the
plan wants Embassy binaries on plain `rust-lld` and retained binaries
on the wrapper, green on every commit.

**Chosen mechanism (Phase A, until retained deletion at M9): keep the
config; rely on the wrapper already being conditional.**
`rust/backend/retained-lld:10-24` only changes behaviour when an
argument is named `libretained.a`: it then strips
`libcompiler_builtins-*.rlib` (so ARM libgcc wins) and appends
`--defsym=__vna_runtime_selected=1`. With no `libretained.a` on the
line it is a byte-for-byte passthrough to the pinned `rust-lld`
(`retained-lld:36-37`). So an Embassy binary built under today's config
already links with effective `rust-lld` semantics, keeps
compiler-builtins (which Embassy wants; it links no libgcc), and the
two invariant files cross-check the marker in opposite directions
(retained `invariants.ld:7` requires it, this dir forbids it), so a
mixed link fails loudly instead of silently. Evidence: P6 runs the
same positive link through raw `rust-lld` and through
`backend/retained-lld`; both pass.

Binding constraints that make Phase A sound:

- The Embassy FatFs C archive (Q4/L8) must **not** be named
  `libretained.a`; use e.g. `libfatfs-embassy.a`, or the wrapper will
  strip compiler-builtins and trip the marker assert — which is the
  intended loud failure, not a silent wrong link.
- No Embassy object may come from `rust/backend/Makefile`
  `retained-objects`; the marker assert enforces the observable half.

**Phase B (M9, after M8 hardware passes):** delete the retained
packages and the wrapper, set `linker = "rust-lld"` in
`rust/.cargo/config.toml`, drop the marker asserts. No intermediate
state is needed.

Rejected alternatives: a per-package `.cargo/config.toml` (Cargo
discovers config from the working directory, so it silently stops
applying when a verb runs from `rust/`); `RUSTFLAGS=-C linker=...` in a
run verb (precedence against target config is order-dependent and
invisible to `size-report` provenance); a custom JSON target (forks
every existing command and fixture for one linker path).

## P6 evidence (2026-12-10, this branch)

`rust/checks/storage-boundary-embassy` (also `rust/run
negative-embassy`) assembles small stubs and links them against
`link_f303.x` + `invariants.ld` with the pinned `rust-lld`:

```text
PASS positive/rust-lld: linked
PASS positive/retained-lld-passthrough: linked
PASS layout GRAPH = 0x10000000
PASS layout __stack_base__ = 0x20000000
PASS layout __stack_end__ = 0x20001000
PASS layout __ram0_end__ = 0x20009ffc
PASS layout spi_buffer in main SRAM = 0x20001000
PASS a/flash-crosses-0x08023800: rejected: firmware overlaps saved data
PASS b/dma-buffer-in-ccmram: rejected: workspace must fit in DMA SRAM
PASS c/non-graph-in-ccmram: rejected: .ccmram must contain only GRAPH
PASS d/rogue-in-ccmram-graph: rejected: .ccmram.graph must hold exactly GRAPH
P6: all Embassy linker cases behaved as required
```

All three plan cases fail loudly today, plus case (d). Case (a) now
requires the named ported retained assert in the linker output, so
it would fail if that assert were deleted and only a generic region
overflow remained. Case (b) is caught first by the retained
`spi_buffer` SRAM assert (the GRAPH-only assert would also fire).
Case (d) is the red-team addition: a rogue symbol in GRAPH's own
`.ccmram.graph` section passes the case (c) equality but breaks the
exact 8,062 B span assert. The Unicorn half of FEASIBILITY P6
(GRAPH zero after `pre_init`) is covered since L4/M1 by
`checks/boot.py --embassy`. The retained `checks/storage-boundary`
is unchanged and still covers both retained boards.

## P3 readiness: what is still missing

The P3 command (plan M0) is:

```sh
cd rust && cargo build --locked --release --target thumbv7em-none-eabihf \
    -p nanovna-h4-embassy --features instrument
```

As of W1 the command runs and links (result below).  Items 1-2 and 6
are done; 3 is partial (stub drivers, no PAC touches except
TIM2/UID/flash views); 4-5 remain open for L4/P4:

1. **L1 pins. Done (W1).** The M0 pins are in this package's
   `Cargo.toml` and in `rust/Cargo.lock` (one online `cargo fetch`,
   then `--locked --offline` works).
2. **Workspace wiring. Done (W1).** Workspace member, no local
   `[workspace]` table, `instrument = ["dep:vna-app"]`, and
   `[patch.crates-io] embassy-usb` in `rust/Cargo.toml`.
3. **Board implementation with real call shapes** (FEASIBILITY P3):
   every `vna-hal` trait implemented with production buffer sizes and
   PAC register touches (return-default bodies allowed); the transport
   slice (TIM7 `InterruptExecutor`, CDC-ACM, USART1 PAC IRQ, rings)
   from L5 over L2's patched USB; TIM2 board clock from L4. The byte
   arrays in `src/lib.rs` are replaced by the real `GRAPH`, `T13_APP`
   and the `config` `.set`.
4. **Entry (L4).** `src/main.rs` with `#[cortex_m_rt::entry]`, the
   assembly `__pre_init`, and a check of `link_f303.x` section names
   against pinned cortex-m-rt 0.7.7. Adding `src/main.rs` switches on
   the `-Tlink_f303.x` wiring in `build.rs`.
5. **P4 stack size** replacing the 4 KiB `PROVIDE`, then re-check main
   SRAM: `__ram0_end__ - __ram0_free__ >= 2,048 B` after the stack.
6. **Size provenance (L1/L9). Done.** `size-report` prints
   package/target/features/linker provenance (see the P3 result).

### P3 arithmetic template (fill at each milestone, plan M0/M3–M5)

Ceiling: 145,408 − 5,824 reserve = **139,584 B** (owner-approved
Q5 reserve cut 2026-12-10, DECISION rev 6 amendment; the original
10,240 B reserve gave 135,168 B and the P3 table below records the
shrink history against it). Pass rule:
`linked flash + remaining allowances <= 139,584`. Starting allowance
total is **9,216 B**, so with everything outstanding the linked slice
must be **<= 125,952 B**. Proposed starting split, from FEASIBILITY
§3.3 current-cost figures at the 2× PAC re-implementation end:

| Stub replaced by | Allowance (B) | Measured delta (B) | Remaining (B) |
|---|---:|---:|---:|
| I2C1 (L6) | 1,200 | see combined | 0 |
| SPI1+DMA (L7) | 2,000 | see combined | 0 |
| I2S/audio (L6) | 700 | see combined | 0 |
| ADC/DAC/GPIO/EXTI (L7) | 1,400 | see combined | 0 |
| RTC (L4) | 1,000 | see combined | 0 |
| Flash port (L4) | 500 | see combined | 0 |
| Clock/system/DFU (L4) | 800 | see combined | 0 |
| SD storage (L8/M5) | 0 (already live via M4) | 0 | 0 |
| Unassigned margin | 1,616 | — | 0 (now headroom, below) |
| **Total** | **9,216** | | **0** |

| Line | Value (B) |
|---|---:|
| Linked slice flash (P3 ELF, `size-report`) | 137,968 |
| + remaining allowances | 0 |
| = projection | 137,968 |
| Ceiling | 139,584 |
| Headroom (ceiling − projection) | 1,616 |
| Verdict (projection <= ceiling, 0 B allowances after M5) | PASS at the owner-approved 5,824 B reserve (failed the original 135,168 B ceiling by 2,800 B; see below) |

L4/M1 re-run (2026-12-10): the three L4 allowances above (2,300 B
combined) are replaced by one measured release-link delta, because
the rows landed in shared commits with the `__pre_init`/linker work
and cannot be split honestly per row: 122,904 − 120,528 (the W1
slice below) = **+2,376 B measured**, 76 B over the combined 2,300 B
allowance. The projection absorbs it from the unassigned margin and
stays 5,348 B under the ceiling. `rust/run check-embassy` carries
the same remaining figure.

L6/M3 re-run (2026-12-10): the two L6 allowances (1,900 B combined)
are likewise replaced by one measured delta: 125,768 − 122,904 =
**+2,864 B measured**, 964 B over the combined allowance (the PAC
drivers, the DMA handler/gate/dump-capture path and the embassy
GPIO AF setup for PB8/PB9/PB12/PB13/PB15). The projection absorbs
it and stays 4,384 B under the ceiling, with 8,208 B main SRAM
free below the DFU word. M3 evidence: `checks/h4_i2c.py --embassy`
20/20 + PE retries + reload (strict-verified against the pinned
4837afc fixture), `checks/audio_p5.py` copy/IRQ/PRIMASK accounting;
both are wired into `rust/run check-embassy`.

L5/M2 re-run (2026-12-10): the linked slice is now **129,884 B**
(static SRAM 30,260 B, 6,600 B free below DFU after the 4 KiB
stack placeholder). The measured M2 delta over the M1 link is
129,884 − 122,904 = **+6,980 B**. The table above has no transport
allowance row, because the W1 slice already claimed the transport
construction shapes; against the only uncommitted money in the
table, the 1,616 B unassigned margin, M2 is 5,364 B over. The
delta is the real pump code replacing the polled-once shapes:
one joined TIM7 task (device run loop plus four 1-packet-per-poll
pumps), the `BufferedUart` async read/write futures and
`set_baudrate`, the bus-event handler and generation path, and
the foreground `Cdc`/`Uart` ring ends. On its own (pre-M3) base, with the 6,916 B for L6-L8 then
still outstanding, the projection was **136,800 B, 1,632 B
over the 135,168 B ceiling**. `rust/run
check-embassy` therefore reports `p3-slice-arithmetic` as FAIL
by name; closing the gap needs a size decision (owner reserve
in plan Q5, or savings found at integration), not an allowance
edit in this lane. The `.stack` stays at the 4 KiB placeholder
per the lead P4 note (bound sites are re-derived once at M6),
so the SRAM free figure must be re-checked then.

Combined M2-on-M3 re-run (2026-12-10, size-shrink lane): M2
rebased onto the landed M3 master (`24548311`), so this is the
first link with both the real transport and the real I2C/audio
drivers. Remaining allowances are 9,216 - 2,300 (the three L4
rows) - 1,900 (the two L6 rows) - 0 (M2 has no row) = **5,016 B**
(SPI 2,000 + ADC/DAC/GPIO/EXTI 1,400 + unassigned 1,616). The
combined linked slice is **132,724 B** (static SRAM 30,508 B,
6,352 B free below DFU after the 4 KiB stack placeholder), so
the projection was 132,724 + 5,016 = **137,740 B, 2,572 B over
the ceiling**. The naive sum of the separate-base links was
129,884 (M2) + 2,864 (M3 delta) = 132,748 B, so the two lanes
share only 24 B; the deltas are essentially additive. That
was the number the size-shrink lane had to beat, by shrinking
drivers before any reserve change (plan DECISION rev6 Q5);
the outcome is the next paragraph.

Attribution of the transport delta on this combined base
(132,724 - 125,768 = +6,956 B over M3; +6,980 B over M1 on its
own base), from `arm-none-eabi-nm -S` symbol diffs between the
M3 and combined release ELFs (net symbol delta +6,626 B, the
rest is rodata and alignment): the joined TIM7 task poll
future is 7,344 B and the new `transport()` setup is 2,956 B,
replacing the polled-once W1 `transport()` at 6,924 B, for a
net +3,376 B in the task/setup pair. The foreground
`Cdc`/`Uart` ends and their console wrappers add about 760 B,
the SPSC ring slice ends about 320 B, the bus-event handler
path (`handle_bus_event` closure, delegated control-IN,
`Builder::handler`) about 470 B, the `embassy-stm32` USB bus
poll and stall paths about 320 B, and the USART side outside
the task poll (`find_and_set_brr`, `BufferedUartTx/Rx` drop
glue, atomic-ring ends) about 410 B; the `BufferedUart` async
read/write futures and `set_baudrate` are inlined inside the
7,344 B task poll. Removed on the other side: the W1
pump-probe task (96 B), the stub `Cdc`/`Uart` bodies (about
60 B) and 100 B of the USART1 IRQ handler. There is no
`core::fmt` growth: the panic symbols are 8 B abort stubs in
both links.

Size-shrink outcome (2026-12-10): the USART half of that
attribution is now a PAC interrupt handler (plan M2 allows
either shape). IRQ 37 at the P2 byte from src/clock.rs moves
one byte per RXNE or TXE event directly on the unchanged
64 B rings, the foreground write sets TXEIE to start a drain,
and baud keeps the retained `16..=65535` validation and the
same oversampling-16 BRR for every validated baud, written
directly under PRIMASK. That removes the two TIM7 UART pump
futures, the `BufferedUart` internal buffers and its async
futures: 132,724 -> 129,716 B. Sharing one ring slice
implementation across the 64 B and 128 B rings took 40 B
more, to **129,676 B** (static SRAM 29,964 B, 6,896 B free
below DFU). The projection is now 129,676 + 5,016 =
**134,692 B, 476 B under the ceiling**, with no allowance or
reserve change. A pump-loop restructure measured at 24 B
was rejected because it could drop a popped CDC packet on a
disconnect race. What would still not fit: the SPI and
ADC/DAC/GPIO/EXTI allowances (3,400 B of the 5,016 B) are
estimates for code that is not in this link, so this margin
absorbs at most 476 B of overrun on those rows plus the
1,616 B unassigned margin already counted in the 5,016 B.

L7/M4 re-run (2026-12-10): the two L7 allowances above (3,400 B
combined) are likewise replaced by one measured delta, because the
SPI/GPIO and analog commits landed together and the generic
`vna-sd`/`vna-drivers`/`vna-app` instantiations re-specialize with
them: 131,564 − 122,904 = **+8,660 B measured**, 5,260 B over the
combined allowance. Most of the growth is not the drivers' own
symbols (about 1.5 KiB) but code the return-default stubs had let
the optimizer fold or prune: SD card, LCD, touch, input, and
browser paths now reach real register traffic, so their generic
bodies link at production size. With only the L7 rows replaced,
3,516 B of allowances remain (L5 has no row; L6 I2C 1,200 + audio
700 and the 1,616 B margin are still shared with the parallel
lanes, so their landings spend from this same 3,516 B, not from a
fresh budget) and the projection is 131,564 + 3,516 = **135,080 B,
88 B under the ceiling**. `rust/run check-embassy` carries the
3,516 B figure. Main SRAM free below DFU is 8,392 B at the 4 KiB
stack placeholder.

Combined M1+M2+M3+M4 re-run (2026-12-10, M4 shrink lane): M4
rebased onto master `ff639a73` (129,676 B, reproduced exactly).
The first combined link is **138,368 B** (static SRAM 30,020 B,
6,840 B free below DFU), a delta of **+8,692 B** over master
(named-symbol delta +8,659 B by `checks/size-report --map
--functions` on both ELFs; the rest is alignment/rodata).
Attribution of that delta, net by symbol: `vna-app`/`vna-core`
display, input and device code that the return-default stubs
had let the optimizer prune **+3,228 B** (largest:
`ui::normal::lever` 620 B and `ui::keypad::click` 612 B, both
absent in the master link, plus touch/browser/menu paths);
symbols parameterized by `spi::Spi1Dma` **+2,290 B** and by
`gpio::Pin` **+1,002 B** (the `vna-sd` SD-card and
`vna-drivers` LCD generic bodies at production size, net of
their stub instantiations); the M4 drivers' own named symbols
**+2,224 B** (`spi.rs` 1,338 B, `adc.rs` 336 B, `dac.rs`
192 B, `gpio.rs` 242 B, `exti.rs` 116 B, overlapping the two
generic rows above); driver construction inlined into
`instrument`/`boot` about **+590 B**; Embassy DAC/GPIO helpers
only **+54 B** named, with most Embassy DAC cost inlined inside
the 192 B `Dac::write`. So most of the delta is instrument
code the finished device needs regardless of driver shape, not
driver fat. Two honest shrinks followed: a PAC DAC
transliteration for the Embassy `DacChannel` (-240 B,
`src/dac.rs`) and slice iterators for by-value array iterators
in the M4 init paths (-160 B). The result is **137,968 B
linked, 6,856 B SRAM free**; projection 137,968 + 1,616 =
**139,584 B, 4,416 B over the original ceiling**. The owner
approved closing that by reserve alone on 2026-12-10, cutting
the Q5 reserve from 10,240 B to 5,824 B (DECISION rev 6
amendment), so the projection now passes exactly at the new
139,584 B ceiling with zero headroom. No further shrink in this lane is an optimization:
the remaining live items are the lever/keypad/touch UI, the
SD/FatFs browser and save paths, and the LCD generic bodies,
so removing them is a product change. `rust/run check-embassy`
carries the 1,616 B figure and the 139,584 B ceiling and
reports `p3-slice-arithmetic` PASS at this number.

L8/M5 re-run (2026-12-10): storage had no allowance row because
`SdCard`/`SdDisk`/C FatFs were already live in the instrument
link via `vna-app` over the M4 `Spi` Hal type (map/nm show
`disk_*`/`get_fattime`/`f_mount` from `vna-fatfs`, no retained
glue symbols). `src/sd.rs` spells the scoped board construction
(`Spi1Dma` + `BoardClock` + RTC fattime, `HWorkspace::storage()`
split) and probe cases 1/17 exercise it, so the measured M5
delta is **0 B**: linked stays **137,968 B**, remaining
allowances are **0 B**, and the final driver P3 is
137,968 <= 139,584 with **1,616 B headroom** to the ceiling.
`rust/run check-embassy` now carries the 0 B allowance figure
and runs `stack.py --embassy`/`h4_exfat.py --embassy` as
`repoint-stack`/`repoint-h4_exfat`.

#### P3 slice result (W1, 2026-12-10)

Command and `size-report` output (provenance on the second line):

```text
$ cd rust && cargo build --locked --release --target thumbv7em-none-eabihf \
      -p nanovna-h4-embassy --features instrument
$ checks/size-report <elf> <arm_bin> --package nanovna-h4-embassy \
      --target thumbv7em-none-eabihf --features instrument --linker-kind retained-lld
nanovna-h4-embassy: flash 120528 B; static SRAM with alignment 28404 B; PSP 0 B; MSP 4096 B; free below DFU 8456 B
nanovna-h4-embassy: provenance package=nanovna-h4-embassy target=thumbv7em-none-eabihf features=instrument profile=release linker=retained-lld elf=...
```

The linked slice is 120,528 B, so it fits the 125,952 B limit while
all 9,216 B of allowances are outstanding, and the projection
129,744 B is under the 135,168 B ceiling.  Main SRAM has 8,456 B free
below the DFU word after the 4 KiB stack placeholder, which is over
the 2,048 B floor.  The stack size is still the placeholder, not the
P4 `bound.py` result, so that floor must be re-checked at P4.

**P4 stack bound (2026-12-10, P4 lane).** `bound.py` on this ELF
(release sha256 `16865e15…`, DWARF pair `14e2cbb4…`) gives a
single-MSP bound of **2,088 B**; required `.stack` is **2,344 B**
(`0x928` = bound + 256 B, 8-aligned), recorded in
`rust/checks/size/stack/h4-embassy.toml:1` for L4 to place as
`__stack_size__`. At 2,344 B, main SRAM free is 40,956 − 28,404 −
2,344 = **10,208 B**, over the 2,048 B floor. The 4 KiB placeholder
above also contains the bound. The number covers only this P3 slice
(stub-driver IRQs are `DefaultHandler` aliases; see the profile
header) and must be re-derived as M3/M4 drivers land.

In the link today: `embassy_stm32::init` with the TIM4 time driver,
the real `vna_app::load_config`/`boot`/`step` and `Port::draw` call
shapes over stub board drivers (`src/stubs.rs`), the real `GRAPH`
(8,062 B, sole `.ccmram` resident), `T13_APP` with the `config` `.set`,
the TIM7 `InterruptExecutor` with one spawned task, the patched
`embassy-usb` device build and `run_until_suspend` future, the CDC
endpoint read/write futures, and `BufferedUart` construction at the
production buffer sizes.

Updated with L5/M2 and L6/M3: the link now also carries the real
transport - the joined TIM7 task that owns the USB device future
and the CDC pumps plus the USART1 PAC IRQ handler
(`src/usb.rs`, `src/usart.rs`), the
SPSC rings (`src/ring.rs`), the PA12 disconnect pulse, the bus-event handler and
`usb_generation`, the real foreground `Cdc`/`Uart` impls, and
the real PAC I2C1 and I2S2/audio drivers (`src/i2c.rs`,
`src/audio.rs`).

Updated with L7/M4: the link now also carries the real SPI1+DMA,
ADC, DAC, GPIO and EXTI drivers (`src/spi.rs`, `src/adc.rs`,
`src/dac.rs`, `src/gpio.rs`, `src/exti.rs`).


Missing call shapes, exactly (combined M1+M2+M3+M4): the P4
stack size is still the placeholder. The M1 platform types
are real since L4, M2 transport since L5, I2C1/I2S2 since L6,
and SPI/ADC/DAC/GPIO/EXTI since L7. The combined re-measure in the table above satisfies
linked + 1,616 <= 139,584 at the owner-approved reserve, so the
P3 arithmetic passes with zero headroom; any further growth
(L8 storage delta beyond the 1,616 B unassigned margin, M6
integration) breaks it again and returns to the owner.
Each driver landing replaces its allowance with the measured
release-link delta (same ELF before/after, map attached); the
milestone fails if the projection exceeds 139,584 B at any step.

### M6 integration record (2026-12-10)

Final numbers on the current instrument ELF, against the
FEASIBILITY budgets (`docs/rust-port/FEASIBILITY.md` and the
owner-cut reserve, DECISION rev6 amendment):

| Quantity | Measured | Budget | Verdict |
| --- | ---: | ---: | --- |
| Linked flash (`size-report`, retained-lld) | 137,968 B | <= 139,584 B, allowances 0 B | PASS, headroom 1,616 B |
| Static SRAM above stack (`.data`+`.bss`) | 30,004 B | — | — |
| P4 single-MSP stack bound (`bound.py`, current ELF + full-DWARF pair) | 3,352 B | placed stack >= bound + 256 B | see next row |
| Placed stack `__stack_size__` (`link_f303.x`) | 3,608 B (`0xe18`) | bound + 256, 8-aligned | PASS |
| Main SRAM free after placement | 7,344 B | >= 2,048 B | PASS |
| Dynamic MSP paint (max of instrument scenarios, SD modal and exFAT probes) | 1,768 B | paint <= bound; paint + 104 <= placed | PASS, reported separately in `check-embassy paint-vs-bound` |

The stack placement does not change flash (`.stack` is NOLOAD
RAM at `0x20000000`): linked flash was 137,968 B before the
placement commit and is 137,968 B after it (`size-report` on
both links). The P4 re-derivation and its per-site evidence are
recorded in the `rust/checks/size/stack/h4-embassy.toml` header;
the earlier 2,344 B P3-slice figure above is historical and was
never placed.

Linked Unicorn coverage on this ELF at M6
(`rust/checks/instrument_stack.py --embassy`, all production
boot + step loop; console via the USB ring seams, DIRECT;
audio/TIM2 handlers on the live MSP): version, capture,
queue-full, sd-list, dma-recovery, scan (5-phase C-exact
gamma judges) and flash-persistence (3 phases, C-oracle record
judges from `instrument_flash.py`) pass, with per-scenario MSP
paint 1,344-1,496 B. With the M5 h4_exfat executions that is 8
of the 16 plan-M6 H4 executions green on the Embassy ELF.
Still NOT-RUN on this ELF, FAIL by name in `check-embassy`:
rf-recovery, rf-power-auto, rf-power-stale (need Embassy
Device config offsets for RfRecovery/RfPower; driver-level
evidence in `h4_i2c.py --embassy`/boot, M5), script-busy,
save-wait, script-display, script-display-uart (ModalConsole
is ChibiOS-shaped), and h4_touch (retained-scheduling driver).
Retained regressions at M6: `rust/checks/instrument-images`
24 linked scenarios pass; `tests/host-sim/run --use-tree check`
and `verify-f303` (S0_h4 + S0_h4_rle8) pass; `rust/run test`,
`build-h4` and `check-headless` paths are untouched by this lane.

### M6b harness closure (2026-12-11)

The last eight executions above now run on this ELF and
`rust/run check-embassy` exits 0 (16/16): rf-recovery,
rf-power-auto and rf-power-stale run the retained
RfRecovery/RfPower judges unchanged (the Embassy link exports
`T13_APP` and the `config` alias; `instrument_rf.app_layout`
asserts the DWARF-pair AppState offsets — props@28,
config@16280, Properties 16,252 B — against them);
script-busy, save-wait, script-display and
script-display-uart run the retained ModalConsole judges over
the ring seams (DIRECT prime fill at the judged write, host
drain at the production write wait, MSP depth at that wait
against the placed stack, display records at
`Spi1Dma::begin`); `h4_touch.py --embassy` runs the same
TouchHardwareModel, stages, final judges and controls with
ADC1_2/TIM2/TIM7-class Embassy scheduling. Per-scenario paint
for the new eight: 1,344-1,664 B.

### M7 offline default flip (2026-12-11)

The offline H4 default is now this board. `rust/run
build-h4-embassy` builds the instrument ELF, `rust/run size`
reports it beside the retained sizes, and `rust/run check` runs the
unchanged retained sequence and then `check-embassy`, so both gates
must pass for the default verb to pass. The retained `build-h4`,
`check` retained steps and `check-headless` keep their old behavior,
because the retained backend stays the shipping fallback until M8
passes on a real H4 and deletion is M9 work only.

Provenance is now a gate, not a note. `build.rs` emits the release
link map and `rust/checks/embassy-provenance.py` reads it inside
`check-embassy`, so the gate fails by name if any input object comes
from the retained backend or its C glue. At the flip the map named
16 link inputs (one LTO object, the two FatFs objects and compiler
builtins) with zero retained-backend objects, and the pinned
`libfatfs.a` (`ff.o` and `ffunicode.o`, SHA-256 `807c82f7…` in that
build) was copied beside the ELF with a `.provenance` record. The
script records the hash per build, so a later build re-records its
own archive rather than trusting this number.

Measured at the flip and unchanged from M6b: flash 137,968 B of the
139,584 B ceiling (5,824 B reserve), P4 bound 3,352 B in a placed
3,608 B stack, and 16 of 16 H4 executions green in `check-embassy`.
Hardware stays blocked. M8 still owes the whole bench list (DFU,
USB on real hosts, I2S and I2C waveforms, audio latency, stack paint
after soak, save-while-sweeping and OSLT accuracy), and no cell in
`docs/rust-port/MATRIX.md` moved for M7.

## Pin-mode audit vs retained `board.h` (M8 follow-up)

Every GPIOA/GPIOB pin of the retained static table
(`NANOVNA_STM32_F303/board.h` VAL_GPIOA_* `:134-229`, VAL_GPIOB_*
`:250-345`; all retained OTYPER fields are push-pull) checked against
this board. "Reset" is the F303 GPIO reset state (input floating,
except the debug/JTAG pins). Verdicts: **ok** = Embassy configures an
equivalent mode, **changed** = fixed by `gpio::init_board_pins()`
from `main` under the startup mask, **justified** = differs with no
functional risk (never read, no external driver to fight, or an
Embassy HAL owns the pin).

| Pin | Retained (board.h) | Embassy | Verdict |
|---|---|---|---|
| PA0 free | input, PD, 2M (`:134,166,182`) | not configured (reset input); no code reads PA0 | justified: unread input, pull has no reader |
| PA1/2/3 buttons | input, PD, 2M (`:135-137,183-185`) | `exti.rs` `Inputs::new` sets `InputPullDown` per pin before enabling EXTI 1-3; read live in `stubs.rs` `buttons` | ok |
| PA4 VBUS | input, PU (`:138,186`) | not configured (reset input, same mode); no code reads PA4 (USB FS has no VBUS sense here) | justified: mode matches, pull unread |
| PA5 DAC2 backlight | analog, float (`:139,187`) | `dac.rs:60` sets `Analog` in `DacPort::init`, before `CR EN2` (`:61`), on the first backlight write in boot | ok: analog precedes DAC enable |
| PA6 XP / PA7 YP | analog, float (`:140-141,188-189`) | dynamically reconfigured by vna-core touch (`ui/input.rs` `touch_prepare_sense`/`touch_check` via `Pin::configure` in `gpio.rs`); `touch_prepare_sense` runs in `vna_app::boot` before the touch timer and watchdog start | ok: dynamic config covers the static start state; before it the pins are hi-z inputs on a passive panel and are never sampled |
| PA8 MCO | alternate AF0, PU, 100M (`:142,174,190,222`) + `STM32_MCOSEL_PLLDIV2` (`mcuconf.h:52`) | not configured; `clock::embassy_config` sets no MCO source | justified: no consumer on H4 (codec MCLK is Si5351 CLK2, `vna-drivers/src/si5351/mod.rs:12`); AF alone without an RCC MCO source drives nothing, and enabling the RCC source would be a clock change, not a pin fix |
| PA9/PA10 USART1 | alternate AF7, float, 100M (`:143-144,175-176,191-192,223-224`) | `usart.rs` `init`: Flex AF7, TX push-pull medium, RX floating input | ok: TX speed class differs only (medium is ample at the board baud rates) |
| PA11/PA12 USB DM/DP | alternate AF14, float, 100M (`:145-146,225-226`) | owned by `embassy_stm32::usb::Driver::new` (`main_arm.rs`), after `usb::disconnect_pulse` drives PA12 push-pull low | ok: HAL owns |
| PA13/PA14 SWD | alternate AF0, PD, 100M (`:147-148,195-196,227-228`) | left at reset debug state by `embassy_stm32::init` | justified: debug pins stay debug; reset pulls are the SWD-correct ones |
| PA15 LCD_RESET | output PP, PD, 100M, AF0, ODR high (`:149,165,181,197,213,229`) | was never configured: `Pin::set_high` writes BSRR only, so the `Lcd::init` reset pulse drove a JTDI-mode pin; the panel worked via its power-on reset | **changed**: `gpio::init_board_pins` presets ODR high, then output PP / PD / speed 3 / AF0, exactly the retained fields |
| PB0 XN / PB1 YN | analog, float (`:250-251,298-299`) | dynamically reconfigured like PA6/PA7 (XN/YN in `touch_prepare_sense`/`touch_check`) | ok: see PA6/PA7 |
| PB2 SD_GP1 (BOOT1) | output, PU, high (`:252,300,316`) | not configured (reset input); no code reads or writes PB2 in either firmware | justified: BOOT1 is sampled at reset only; an input cannot fight the SD socket |
| PB3/PB4/PB5 SPI1 | alternate AF5, PU, 100M, high (`:253-255,285-287,301-303,333-335`) | `gpio::init_spi_bus_pins`: AF5, PU, speed 3, ODR high | ok, and **changed** timing: now also called from board setup (was only `Spi1Dma::new`) |
| PB6 LCD_CS / PB7 LCD_CD | output, PU, 100M, high (`:256-257,288-289,304-305,320-321`) | same `init_spi_bus_pins` | ok, **changed** timing as PB3: CS is driven deasserted from board setup, not from first SPI construction |
| PB8/PB9 I2C1 | alternate AF4, PP, PU, 100M (`:258-259,274-275,290-291,306-307,338-339`) | `i2c::init`: Flex AF4 push-pull pull-up very-high, from board setup | ok |
| PB10 SD_GP2 (SD_CD net) | output, PU, high (`:260,308,324`) | not configured (reset input); no code reads PB10 (card presence is by SPI command, `sd.rs`) | justified: unread; input cannot fight the socket switch |
| PB11 SD_CS | output, PU, 100M, high (`:261,293,309,325`) | `gpio::init_spi_bus_pins` | ok, **changed** timing as PB6 |
| PB12/PB13/PB15 I2S2 | alternate AF5, PU, 100M (`:262-263,265,342-343,345`) | `audio::init_pins`: Flex AF5 push-pull pull-up very-high, from board setup | ok |
| PB14 I2S2_MISO (free) | alternate AF0, PU, 100M (`:264,312,344`) | not configured (reset input); I2S2ext is unused (half-duplex RX on PB15) | justified: AF0 routes no I2S function; pin is unread |

Outside GPIOA/B the retained tables are template fill (GPIOD/E all
input pull-up, GPIOF all input floating) except PC13 LED (output,
`board.h:368`; no firmware code in either stack drives it), PC14/15
LSE and PF0/1 HSE, which the Embassy RCC init owns through
`clock::embassy_config`. No change.

## Diagnostic image (M8 items 5-6)

A separately built, self-reporting image for HARDWARE-HANDOFF.md
section 9 items 5 and 6. **This image is never the production
image.** Flashing it needs its own named flash authorization, and
its digest must be recorded in the run provenance beside the
production digest (section 9.1 row 7). Everything diagnostic is
behind the board `diagnostic` cargo feature
(`diagnostic = ["instrument", "vna-core/diagnostic"]`) and is
compiled out of the production `instrument` build: production
linked flash stays 138,648 B and the production console table
stays 47 commands with byte-identical `help` (the `latdbg`
command does not exist there at all).

Build (from `rust/`; `rust/run build-h4-embassy` takes no extra
cargo args, so use the cargo line it wraps):

```sh
cargo build --locked --release --target thumbv7em-none-eabihf \
  -p nanovna-h4-embassy --features diagnostic
$ARM_GCC_BIN/arm-none-eabi-objcopy -O binary \
  "$CARGO_TARGET_DIR/thumbv7em-none-eabihf/release/nanovna-h4-embassy" \
  nanovna-h4-embassy-diagnostic.bin
```

Measured at introduction (2026-12-13, worktree `diag-image`):
diagnostic `.bin` 140,568 B (+1,920 B over production), inside
the 145,408 B application window. Re-measure on the day; do not
trust this number for a later tree.

Readback is console self-report (owner-approved 2026-12-13; no
ST-Link or analyzer exists at the bench). The command is
`latdbg`, deliberately not listed by `help`:

- `latdbg` — one summary. Fields, exactly as printed:
  - `halves`: `i2s_lld_serve_rx_interrupt` callbacks carrying
    HTIF or TCIF (`src/audio.rs`).
  - `lost`: callbacks where the existing code sets `AUDIO_LOST`
    (both half flags set, an incoherent `vna_audio_copy`, or no
    half flag with the sink set). The diagnostic only counts the
    event; loss and discontinuity behavior is unchanged.
  - `isr_max_us`: max DWT `CYCCNT` span of the `DMA1_CHANNEL4`
    handler body, entry read to exit read, at 72 MHz.
  - `gap_max_us`: max `CYCCNT` delta between successive
    `DMA1_CHANNEL4` handler entries. Nominal period is
    18,000 cycles = 250 us. Excess over nominal is entry
    deferral from any cause (interrupt masking, higher/equal
    priority work, flash-erase stall). It is an observed gap,
    not a PRIMASK measurement.
  - `mask_max_us`: max span of the one board-owned PRIMASK
    setup section in `clock::wait_for_interrupt`, from just
    after `interrupt::disable()` to just before the `wfi`. The
    WFI sleep is excluded (a pending enabled IRQ wakes WFI and
    the unmask follows at once, so the sleep adds no latency).
    This covers that site only; Embassy executor and
    critical-section masking are not separately instrumented --
    their effect is visible in `gap_max_us`.
  - `cyccnt_s`: whole seconds of CYCCNT since it was enabled
    at audio start, modulo the 2^32-cycle wrap (about 59.65 s).
    It proves the counter runs; it is not a wall clock.
  - `stack_used` / `stack_placed` / `paint_exhausted`: item-6
    paint scan with semantics identical to
    `rust/checks/m8_bench.py` `stack_high_water` (first
    non-`0x55555555` word from `__stack_base__`;
    `paint_exhausted=1` means no paint survives and the stack
    may have overflowed -- a failure, not a pass).
  - `ccm_tail`: `ok`, `FAIL`, or `n/a` for the spare-CCM-tail
    pattern test, run at snapshot time over
    `[__ccmram_graph_end__, 0x10002000)` only (two patterns
    written, read back, restored to zero; GRAPH bytes are never
    touched).
- `latdbg reset` — zeroes `halves`, `lost`, and all maxima and
  rebases the gap reference. CYCCNT keeps running. Use it to
  open a clean counting window before a load run.
- `latdbg dump` — streams the raw `.stack` region, then the raw
  8 KiB CCM, as lowercase hex, 32 bytes per line, no separators,
  each region framed by `latdbg-begin <name> addr=0x........ len=N`
  and `latdbg-end <name>` lines. A host script strips the
  markers, unhexifies each region into a binary file, and runs
  `m8_bench.py stack-paint` offline exactly as for an SWD dump.

Judging rule against the owner-approved bound (HARDWARE-HANDOFF
section 9.1 row 10, 2026-12-13): over a run of at least 100,000
half-buffers under the item-5 load, `lost` must be 0 (hard
requirement), and the conservative composed proxy
`isr_max_us + max(0, gap_max_us - 250)` must be `<= 200` (all
microseconds). `mask_max_us` is reported beside it as the named
board-owned masked site; the composed proxy, not `mask_max_us`,
carries the masking term, because it also captures masking this
image does not instrument directly.

Overhead statement: per serviced half, two CYCCNT reads plus one
relaxed atomic increment/max per counter in the DMA handler and
callback (a handful of cycles against the 18,000-cycle period);
one CYCCNT read pair inside the `wait_for_interrupt` masked
setup. `latdbg` itself runs on the measured stack, and
`latdbg dump` holds the console for the length of the transfer:
the paint it reports is the historical high-water including its
own frames. Counters are plain relaxed atomics touched only from
the DMA IRQ and the console path; a `latdbg reset` issued while
audio runs can lose an increment that is in flight at that
instant. DWT `CYCCNT` is enabled once at audio start
(`DEMCR.TRCENA`, `DWT_CTRL.CYCCNTENA`, counter zeroed;
`src/diag.rs`). Before audio starts, `latdbg` reports
`unavailable (no board diagnostic hook)`.
