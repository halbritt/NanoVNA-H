# Embassy harness re-point inventory (L9)

Status at base `ae6f6e50` plus this lane's commits on `wt/l9-verify`.
No Embassy board package or ELF exists yet, so nothing in this file is a
pass record. It lists every hook in the linked Unicorn harnesses that
assumes ChibiOS or retained board symbols, the Embassy replacement from
[EMBASSY-PORT-PLAN.md](EMBASSY-PORT-PLAN.md) §3, and the
production-path versus intercepted classification required by
[FEASIBILITY.md](FEASIBILITY.md) §5.3 and finding F8. Line numbers are
for `ae6f6e50`; re-derive them when a harness changes. The runnable
summary of this file is `rust/run check-embassy`, which fails by name
for each not-yet-re-pointed harness below.

## How to read the classification

F8 requires exit records to split production-path checks from
direct-call or intercepted checks, because the Embassy migration
replaces precisely the intercepted layer (FEASIBILITY.md:795-799).

- **PROD** — production code under test runs; the hook only observes it
  or models hardware registers and memory. These hooks mostly survive
  the port, because register addresses and saved-data layout do not
  change (plan §0 items 1, 2 and 4).
- **SEAM** — production code runs until a named board or kernel
  function, which the harness replaces, forges a return for, or skips
  with `PC = LR`. The seam is the layer Embassy replaces, so every
  SEAM hook must move to the Embassy equivalent before its scenario
  counts as Embassy evidence.
- **DIRECT** — the harness calls a function out of context with
  `emu_start(symbol)`, preloaded registers and a forged exception or
  queue state. DIRECT hooks prove that function in isolation, never
  the production path that reaches it (FEASIBILITY.md:805-815).

`TIMER + 0x24` needs a special note because it looks ChibiOS-specific
but is not. It is the TIM2 counter register `CNT` at `0x40000000 +
0x24`, mapped in `rust/checks/boot.py:34`.
The plan keeps TIM2 untouched as the 100 kHz application clock while
Embassy time moves to TIM4 (plan §3.2 time row), so `TIMER + 0x24`
read hooks stay valid on the Embassy ELF. What changes is only the
companion `CCR2` wake logic at `TIMER + 0x34`, `DIER` at `TIMER +
0x0C` and `SR` at `TIMER + 0x10`, because the handler that arms it
changes from the ChibiOS virtual timer to the board crate's own TIM2
handler. Those rows are marked SEAM where the harness also forges the
timer callback.

## Summary by harness

| Harness | Entry today | Embassy state today |
| --- | --- | --- |
| `boot.py` | real reset vector | ChibiOS boot markers, not re-pointed |
| `transport.py` | direct stream calls | ChibiOS queues, not re-pointed |
| `boundary.py` | `E5_COMMAND` direct cases | retained SPI and DFU, not re-pointed |
| `stack.py` | direct FatFs and IRQ calls | ChibiOS stacks, not re-pointed |
| `instrument_stack.py` | whole linked scenarios | strongest check, seams not re-pointed |
| `instrument_flash.py` | register model only | mostly reusable, never run on Embassy |
| `instrument_rf.py` | scenario oracle helper | reusable except TIM2 tick read |
| `h4_exfat.py` | whole linked scenario | same seams as `instrument_stack.py` |
| `h4_touch.py` | whole linked scenario | same seams plus touch IRQ symbols |
| `h4_i2c.py` | direct transfer calls | retained glue entry, model reusable |
| `instrument-images` | builds retained ELFs | builds no Embassy ELF |

## boot.py

`rust/checks/boot.py:1`
is the shared foundation: every other harness imports `run`,
`elapse_sleep`, `FLASH`, `TIMER` or `RTC` from it, so its markers gate
all of them.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| `elapse_sleep`, `rust/checks/boot.py:65` | a sleep is `chThdSleep(ticks)` in R0; advance `TIMER+0x24`, return via LR | TIM2-deadline WFI delay, interrupts on (§3.1, §3.2 time row); hook the WFI site, not a kernel call | SEAM |
| RCC/RTC/ADC readiness, `rust/checks/boot.py:115` | scripted ready bits for `stm32_clock_init` polling | same register model for `Config::rcc`, plus assert `PRFTBE` and `I2C1SW` (M1 exit) | PROD |
| boot markers `halInit`, `chSysInit`, `rust/checks/boot.py:138` | ChibiOS HAL then kernel init order | `cortex-m-rt` `Reset`, assembly `__pre_init` paint and CCM zero, `embassy_stm32::init`, `load_config` before USB (§3.2 startup row, M1) | SEAM |
| boot markers `sduStart`, `usbStart`, `rust/checks/boot.py:150` | ChibiOS serial-USB and USB start | patched `embassy-usb` device start on TIM7 executor, PA12 low 100 ms first (§3.2 USB row, M2) | SEAM |
| `chThdSleep` stop, `rust/checks/boot.py:164` | first instrument pass ends in a 100-tick kernel sleep | first pass ends in `vna_app::step` returning to the Thread-mode loop; stop on heartbeat, not on a sleep call | SEAM |
| initial MSP `__main_stack_end__`, `rust/checks/boot.py:178` | ChibiOS two-stack linker symbols | single `.stack` at `0x2000_0000`, vector 0 is `__stack_end__` (§3.1, M1 linker) | SEAM |
| nested-lock halt via `chSysHalt`, `rust/checks/boot.py:226` | `vna_require_unlocked` halts through ChibiOS | no kernel lock exists; replace with a PRIMASK census assertion (P5) or delete with the lock contract | DIRECT |
| `usb_event_cycle` on `observed_usb`, `USBD1`, `rust/checks/boot.py:248` | `usbcfg` event callback table and `USBD1` driver object | `AtomicU32` `usb_generation` bumped from `embassy-usb` bus events; the callback table is gone (§3.2 USB row) | DIRECT |
| `plain_console` ports, `rust/checks/boot.py:284` | wholly replaces `vna_stream_read/write` and `vna_cdc_connected` | SPSC ring ends: push RX bytes in, drain TX bytes out; `usb_generation` fence keeps its meaning | SEAM |

## transport.py

`rust/checks/transport.py:1`
states its own scope in its first line: it exercises the linked board
stream functions and the ChibiOS queues. Every queue symbol below is
deleted by the port, so this file needs a ring-level rewrite, not a
rename.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| `chThdEnqueueTimeoutS` wait forge, `rust/checks/transport.py:60` | blocked waits expire as `MSG_TIMEOUT` (`0xFFFFFFFF`, `rust/checks/transport.py:72`) | ring-space waits are TIM2-deadline WFI loops; expiry is a deadline compare, and USB writes keep the 100 ms stall discard (§3.2 USB row) | SEAM |
| `_port_irq_epilogue`, `rust/checks/transport.py:74` | forged `EXC_RETURN` for the kernel epilogue | no epilogue exists; handlers return by hardware exception return, TIM7 by executor pend | DIRECT |
| queue discovery `ibq*`, `obq*`, `iq*`, `oq*`, `rust/checks/transport.py:79` | four concrete ChibiOS queue objects prove both streams | two SPSC rings per stream (64 B RX, 128 B TX for USB; 64 B RX/TX for USART1) with single-writer indices | DIRECT |
| `USBD1` state byte, `rust/checks/transport.py:92` | `usbstate_t` first in `USBDriver`, `USB_ACTIVE` is 4, suspend is 5 | `embassy-usb` device state plus board `usb_generation`; no driver struct layout to poke | DIRECT |
| `vna_stream_read/write` calls, `rust/checks/transport.py:94` | retained `board_glue.c` stream ABI is the unit under test | foreground `Cdc` and `Uart` trait impls over the rings; keep byte, timeout and partial-transfer cases | DIRECT |
| USART1 vector by table index, `rust/checks/transport.py:161` | retained vector layout, IRQ 37 on H4 | same IRQ number, handler owned by board USART1 PAC code at priority P2 (§3.1) | DIRECT |
| `TIMER+0x24` copy-timing hook, `rust/checks/transport.py:166` | TIM2 `CNT` advances the retained timeout budget | unchanged, because TIM2 stays the application clock (§3.2 time row) | PROD |

Landed with L5/M2: `rust/checks/transport.py --embassy <elf>` boots
the Embassy ELF to `vna_embassy_platform_ready` and then calls the
real foreground ends (`vna_embassy_cdc_*`, `vna_embassy_uart_*` in
`rust/boards/nanovna-h4-embassy/src/{usb.rs,usart.rs}`), driving
the TIM7 ring ends, bus events (`vna_embassy_usb_bus_event`) and
TIM2 timeout advance from the harness (SEAM where named in its
output). It covers CDC echo via the rings, `Cdc::reset` flush,
the full-ring 100 ms timeout and generation recovery, the
USART1 unbounded write, and baud validation with exact BRR
values. NOT-RUN there, by name in its output: the real TIM7
executor and peripheral IRQs (the USART1 PAC IRQ handler runs
only through its simulated ring ends), the IRQ-masked direct
BRR write as the sole baud path, the PA12 pulse timing, WFI
wake delivery, and recall of a TX byte already in TDR. The
one un-intercepted endpoint-level USB path is the host test
`rust/boards/nanovna-h4-embassy/tests/usb_endpoint.rs` (real
`embassy-usb` control machine and CDC data endpoints over the
`Driver` trait), wired as `unintercepted-usb` in
`rust/run check-embassy` alongside `repoint-transport`.

## boundary.py

`rust/checks/boundary.py:1`
drives the stack-probe ELF by writing case numbers to `E5_COMMAND`.
That command word belongs to the retained probe entry in
`rust/boards/retained/probe.rs`, so the Embassy board crate needs its
own probe entry before any case below can run. The register models
for I2C, SPI with DMA, and flash are the reusable part.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| `E5_COMMAND` case select, `rust/checks/boundary.py:110` and `rust/checks/boundary.py:227` | retained probe main dispatches cases 2 to 11 | an Embassy probe binary with the same case numbers, or direct PAC driver calls at M4 | DIRECT |
| audio vector by table index, `rust/checks/boundary.py:140` | DMA1 channel 4 handler must clear only its own IFCR bits | same property for the custom PAC `DMA1_CHANNEL4` handler (§3.2 audio row); keep the IFCR model | DIRECT |
| `vna_spi_wait` direct call, `rust/checks/boundary.py:159` | retained SPI join returns 2 on latched DMA errors | `Spi1Dma` Drop-join and fault latch (§3.2 SPI row, M4 exit list) | DIRECT |
| `vna_dfu` direct call, `rust/checks/boundary.py:179` | retained DFU quiesce list and ROM jump | `System::enter_dfu` must also quiesce TIM4 and TIM7 (§3.2 DFU row); keep the register assertions and add those timers | DIRECT |
| `chThdSleep` resume hook, `rust/checks/boundary.py:215` | probe sleeps go through the kernel | probe delays become TIM2-deadline loops; drop the hook | SEAM |
| scripted clock, 257 ticks per read, `rust/checks/boundary.py:209` | each `TIMER+0x24` read advances time | unchanged TIM2 `CNT` model; re-check timeout budgets against PAC poll loops | PROD |
| `PROBE_PHASE` and `spi_buffer`, `rust/checks/boundary.py:282` | retained probe phase word and 4 KiB SRAM buffer | same buffer contract in main SRAM; case 10 CCM bounce becomes the `.ccmram` GRAPH-only plus tail-bounce check (§3.2 SPI row) | PROD |
| I2C register model, `rust/checks/boundary.py:11` | ISR flags and reload phases of `i2c_v2.c` | same model judges the PAC `I2c1Port`; strict version stays in `h4_i2c.py` (§3.2 I2C row) | PROD |
| flash program model, `rust/checks/boundary.py:87` | KEYR unlock, PG halfword stores, F072 zero quirk | same PAC `FLASH` contract on H4; the F072 expected-store branch becomes retained-only | PROD |

## stack.py

`rust/checks/stack.py:1`
is an F072-only observation harness. On the Embassy programme the
F072 full instrument is stopped (plan §0 item 1), so this file stays
a retained and headless check. Its H4 Embassy successor is the
dynamic paint half of P4: scenario paint maxima on the Embassy ELF,
reported separately from the static `bound.py` bound (plan M6).

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| direct FatFs calls, `rust/checks/stack.py:160` | `f_mount` to `f_unlink` depth on the PSP | C FatFs stays (§3.2 storage row); depth moves to the single MSP and belongs to `h4-embassy.toml` | DIRECT |
| `disk_*` replacement, `rust/checks/stack.py:33` | harness serves sectors in place of `vna-fatfs` hooks | unchanged FatFs disk seam over Embassy `Spi1Dma`; keep for the M5 stack probe | SEAM |
| slow-card `_port_switch` capture, `rust/checks/stack.py:84` | ACMD41 retry sleeps 10 ms by context switch to idle | retry is a TIM2-deadline WFI loop on the same stack; measure depth at the WFI, no switch frame (M5 exit) | SEAM |
| PSP and MSP end symbols, `rust/checks/stack.py:133` | `__process_stack_end__` and `__main_stack_end__` bound two stacks | `__stack_base__` and `__stack_end__` bound one stack; paint is `0x55555555` from `__pre_init` (§3.1) | SEAM |
| named vectors `Vector54` to `VectorBC`, `rust/checks/stack.py:230` | F072 ChibiOS vector names and prio-3 grouping | F072 stays retained; the H4 version uses interrupt names in the 4-level P4 grouping | DIRECT |
| TIM2 one-shot via `TIMER+0x34`, `rust/checks/stack.py:248` | `vna_wait_for_interrupt` arms `CCR2`, `Vector7C` delivers `vna_audio_timeout` | board TIM2 handler only clears `CC2IF` and disarms `CC2IE`; no callback delivery (§3.2 time row) | SEAM |

## instrument_stack.py

`rust/checks/instrument_stack.py:1`
runs whole linked scenarios and is the strongest current check
(FEASIBILITY.md:810-815), but it proves application behaviour, not
USB, NVIC or DMA timing. Its scenario set is the M6 list of 16 H4
executions, so this file is the main re-pointing cost. The port table
at `rust/checks/instrument_stack.py:578`
is the checklist.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| startup order `sduStart`, `usbStart`, `initI2S`, `rust/checks/instrument_stack.py:1113` | retained start sequence with two sleep counts | TIM2, TIM4 and TIM7 start before `vna_app::boot`; I2S start is PAC register writes (§3.1 start order) | SEAM |
| `vna_stream_read/write`, `vna_cdc_connected`, `rust/checks/instrument_stack.py:583` | console bytes forge at the retained stream seam | SPSC ring seam, plus one un-intercepted endpoint-level USB path (M2 exit, FEASIBILITY.md §5.3) | SEAM |
| output queues `obqWriteTimeout`, `oqWriteTimeout`, `rust/checks/instrument_stack.py:598` | modal output waits in ChibiOS queues | TX ring full behaviour; USB keeps 100 ms discard, USART1 blocks (§3.2 rows) | SEAM |
| `_port_switch` saved-switch byte, `rust/checks/instrument_stack.py:601` | modal stack accounting adds the saved context at `+8` or `+12` | deleted; modal depth is plain call depth on the single MSP | SEAM |
| `chThdEnqueueTimeoutS` queue wait, `rust/checks/instrument_stack.py:603` | `queue-full` scenario blocks in the kernel | `queue-full` becomes ring-full with TIM7 still draining; this is the F10 deadlock test | SEAM |
| `chVTDoSetI` and `vna_audio_timeout`, `rust/checks/instrument_stack.py:614` | virtual timer arms the 1 ms audio wait deadline | `CCR2` armed inside PRIMASK in `wait_for_interrupt`; observe `TIMER+0x34` writes instead | SEAM |
| direct IRQ delivery on reset MSP, `rust/checks/instrument_stack.py:1011` and audio synthesis at `rust/checks/instrument_stack.py:1060` | interrupts are direct calls; tones are written into `audio_dma` | keep as DIRECT evidence, but label it so; NVIC nesting and DMA timing stay M8 hardware items | DIRECT |
| `chSysTimerHandlerI` delivery, `rust/checks/instrument_stack.py:1044` | ChibiOS system timer handler wakes the wait | board TIM2 handler; delivery is setting `CC2IF` and calling that handler | DIRECT |
| stack paint bounds, `rust/checks/instrument_stack.py:433` | separate PSP and MSP paint regions with exception allowance | one paint region; report static bound and paint maxima as distinct lines (M6, F7) | SEAM |
| `config`, `T13_APP` via helpers, `rust/checks/instrument_stack.py:357` | saved-data aliases of the retained link | same addresses, re-established as linker assertions in `link_f303.x` (M1, M6) | PROD |
| `USBD1` session setup, `rust/checks/instrument_stack.py:200` | retained callback configures endpoints for `queue-full` | generation bump plus ring flush models a new session; descriptor truth moves to P1 | DIRECT |

**M6 verdict (2026-12-10).** `instrument_stack.py --embassy`
(`embassy_experiment`/`embassy_drive` in the same file) runs the
Embassy instrument ELF production-path: reset boot to the step
loop on `embassy_machine` with the SpiDma/I2c/ADC register models,
console over the `vna_embassy_usb_*` ring seams (DIRECT, harness
scratch stack), DMA1_CH4/TIM2 handlers delivered on the live MSP
at the firmware WFI, one MSP paint region reported separately
from the static P4 bound in `check-embassy paint-vs-bound`.
Green: version, capture, queue-full, sd-list, dma-recovery, scan
(retained C-exact gamma judges) and flash-persistence (below).
NOT-RUN, FAIL by name in check-embassy: the modal four
(script-busy, save-wait, script-display, script-display-uart -
ModalConsole is ChibiOS-queue/thread shaped and needs an Embassy
rewrite over the ring seams plus Device dialog offsets) and the
rf three via instrument_rf.py (next sections). TIM2 CNT is a
read-advance model (+10 ticks/read), so scenario timing is
deadline arithmetic, not a modeled clock rate; NVIC nesting and
DMA timing stay M8 hardware items.

**M6b verdict (2026-12-11).** The modal four now run:
ModalConsole's steps/injection/dialog judges are unchanged,
with prime as a DIRECT `vna_embassy_cdc_write`/
`vna_embassy_uart_write` ring fill at the judged write
(`ModalConsole.judged_start`), wake as host drain at the
production Cdc/Uart write wait (no forged resume; the retained
queue-wait ticks judge becomes the board write timeout
argument), depth as live MSP depth at that wait against the
placed `.stack` (`verify_embassy`), and display records judged
at `Spi1Dma::begin` plus the PB7 DC pad. The serial scenario
selects the UART rings by patching the loaded config
CONNECTION bit before `boot()` creates the Wire (DIRECT;
retained sealed it in flash). RX lines are pushed one at a
time gated on echo, because the ring has no occupancy seam
and retained `next_pass` gates on unconsumed input.

## instrument_flash.py

`rust/checks/instrument_flash.py:1`
is a register model plus fixture oracle, imported by the
`flash-persistence` scenario. It contains no ChibiOS symbol hook at
all: its hooks are on FLASH register addresses at
`rust/checks/instrument_flash.py:137`
and on halfword stores into the flash mapping. It is therefore the
cheapest file to carry over, but `check-embassy` still fails it by
name today because it has never run on an Embassy ELF — reusable is
not the same as run.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| KEYR, SR, CR and store hooks, `rust/checks/instrument_flash.py:179` | none; RM0316 FLASH contract of the retained driver | same contract for PAC `FlashPort` (§3.2 DAC/GPIO/flash row: no implicit erase, readback verify) | PROD |
| erase and program entry counts, `rust/checks/instrument_flash.py:123` | counted in `instrument_stack.py` via `flash_erase_pages` and `vna_flash_program` symbols | count entries at the Embassy `FlashPort` functions; names come from the ELF | SEAM |
| fixture oracles, `rust/checks/instrument_flash.py:42` | pinned C fixture bytes under `rust/fixtures/storage` | unchanged; never regenerate fixtures from Embassy output (plan §3.4 item 2) | PROD |

**M6 verdict (2026-12-10).** Run on the Embassy ELF via
`instrument_stack.py --embassy --scenario flash-persistence`
(save, reset restore, checksum fallback all pass with the
C-oracle judges unchanged). One model change was forced:
`FlashModel`'s KEYR/CR write hooks fire inside Embassy
`unlock()`'s Thumb-2 IT block and perturb Unicorn ITSTATE
(observed as a skipped `ldrh` in `program()`), so the Embassy
model accepts keys and erases at code hooks on the driver's
`#[inline(never)]` erase/program entries and keeps only the
saved-range store hook; the KEYR register sequence itself stays
judged by boot.py --embassy's DIRECT flash cases.

## instrument_rf.py

`rust/checks/instrument_rf.py:1`
is a scenario oracle helper for `instrument_stack.py`. It reads Si5351
register writes, checks RF recovery sequencing, and seeds calibration
through the `config` and `T13_APP` symbols at
`rust/checks/instrument_rf.py:74`.
Those aliases keep their addresses on the Embassy link (M6), so most
of the file carries over.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| TIM2 tick read, `rust/checks/instrument_rf.py:35` | `TIMER+0x24` timestamps each I2C write | unchanged; TIM2 stays the application clock | PROD |
| wakeup counting, `rust/checks/instrument_rf.py:192` | wakeups are the virtual-timer audio callbacks counted by the parent harness | wakeups become completed audio half-buffer deliveries from the PAC DMA handler (§3.2 audio row) | SEAM |
| I2C write model, `rust/checks/instrument_rf.py:23` | register writes of `vna_i2c_transfer` | same writes from `I2c1Port`; NACK and recovery cases keep their traces | PROD |

**M6 verdict (2026-12-10): NOT-RUN on the Embassy ELF.** The
paragraph above is wrong for Embassy in one place: `config` and
`T13_APP` exist as C symbols in the retained link only; the
Embassy ELF keeps that state inside the `CONSOLE` static's
Device, and no harness derives its field offsets from the DWARF
pair yet. rf-recovery, rf-power-auto and rf-power-stale are FAIL
by name (`repoint-instrument_rf`) until a lane derives those
offsets (or adds a board seam) and rewires RfRecovery/RfPower
onto the `instrument_stack.py --embassy` scheduling. The I2C
register model itself already ran against the Embassy driver in
`h4_i2c.py --embassy` (M5).

**M6b verdict (2026-12-11): RUN, judges unchanged.** That
paragraph was also wrong about the symbols: the Embassy link
exports `T13_APP` and `config` as its `.set config, T13_APP +
CONFIG_OFFSET` alias (`main_arm.rs`). Offsets derived from the
full-DWARF pair (AppState props@28, config@16280,
Properties 16,252 B, Config 116 B, DmaRecovery@5) match the
retained assumptions and the C-oracle layout; `instrument_rf`
now asserts them via `app_layout`. Scheduling points move to
the loop_step head (passes), `Monotonic::delay` entries
(sleeps, ticks in R1), `I2s2Audio::start` (audio start) and
the `saved_notice` symbol, all on the
`instrument_stack.py --embassy` slice loop.

## h4_exfat.py

`rust/checks/h4_exfat.py:1`
is a whole-scenario harness with its own copy of the
`instrument_stack.py` seam table at
`rust/checks/h4_exfat.py:591`.
Only its file-specific hooks are listed here; `vna_stream_*`,
`vna_cdc_connected`, `chThdSleep`, `chThdEnqueueTimeoutS`, `chVTDoSetI`,
`vna_audio_timeout`, `chSysTimerHandlerI` delivery at
`rust/checks/h4_exfat.py:747`,
`audio_dma` synthesis at
`rust/checks/h4_exfat.py:580`
and `usb_generation` at
`rust/checks/h4_exfat.py:549`
take the same replacements and classes as in the `instrument_stack.py`
section. The duplication itself is a re-pointing cost: both copies
must move together, or the seam table should be shared first.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| FatFs entry ports `f_mount` to `f_close`, `rust/checks/h4_exfat.py:601` | observe C FatFs calls on the retained link | unchanged C FatFs (§3.2 storage row); symbols survive, addresses do not | PROD |
| `get_fattime` port, `rust/checks/h4_exfat.py:605` | retained RTC glue supplies FatFs time | `RtcPort::fat_timestamp()` (M5); value contract unchanged | SEAM |
| SD and SPI wire model via `spi_model` | retained `spi_bus.c` DMA shapes | `Spi1Dma` polled shapes; CH2 and CH3 interrupt sources stay disabled (§3.2 SPI row) | PROD |

## h4_touch.py

`rust/checks/h4_touch.py:1`
has the third copy of the seam table, at
`rust/checks/h4_touch.py:439`,
plus touch-specific retained symbols. The shared entries take the
`instrument_stack.py` replacements.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| `Vector88` ADC1_2 vector, `rust/checks/h4_touch.py:353` and `rust/checks/h4_touch.py:450` | vector slot 34 holds the ChibiOS-named handler | `ADC1_2` handler at priority P2; AWD1 masks itself on IRQ (M4 exit) | DIRECT |
| `handle_touch_interrupt`, `vna_touch_mask`, `vna_start_touch_timer`, `rust/checks/h4_touch.py:451` | retained `board_glue.c` touch entry points | `Analog` PAC ADC2 plus TIM3 TRGO code in the board crate (§3.2 ADC row) | SEAM |
| TIM3 stepping against `TIMER+0x24`, `rust/checks/h4_touch.py:708` | modeled 1 kHz TRGO must not re-fire while masked | unchanged TIM3 and TIM2 registers; mask state now lives in PAC ADC registers | PROD |
| `usb_generation` seed, `rust/checks/h4_touch.py:340` | write 1 to the retained generation word | same `AtomicU32` word by symbol, once the board crate names it | SEAM |

**M6b verdict (2026-12-11): RUN (`h4_touch.py --embassy`).**
Same `TouchHardwareModel`, stage sequence, shared
`_final_judges` and four controls (all reject). Embassy
points: `ADC1_2` at vector slot 34 with priority byte 0x20;
mask-in-ISR judged by ADC2 IER/ISR state after each IRQ
(the retained glue entries are inside that handler now);
passes at the loop_step head; sleeps at `Monotonic::delay`
entries with the same tick values (100/4000/5000); TIM2
deadline via CCR2 and the board `TIM2` handler; audio via
`DMA1_CHANNEL4`; console over the USB ring seams (DIRECT);
single-MSP paint against the placed `.stack` replaces the
two-stack PSP accounting. TIM3 TRGO stepping remains a
modeled 10 ms cadence against TIM2 CNT read-advance, not a
modeled clock rate.

## h4_i2c.py

`rust/checks/h4_i2c.py:1`
is the strict 20-case register-model test that M3 must keep at 20/20.
Its clock is a poll count, so the 20 ms deadline is a budget and not
elapsed time (FEASIBILITY.md:816-818); that limit stays true after
re-pointing and must stay in the exit record.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| boot via `run(stop_at_instrument=True)`, `rust/checks/h4_i2c.py:286` | retained boot reaches `vna_rust_main` with I2C in init timing | Embassy boot reaches board setup; assert `I2C1SW` and init `TIMINGR` there (M1, M3) | SEAM |
| `vna_i2c_working_timing` direct call, `rust/checks/h4_i2c.py:290` | retained glue switches `TIMINGR` to the 900 kHz value | `I2c1Port::use_working_timing()` (§3.2 I2C row) | DIRECT |
| `vna_i2c_transfer` direct calls, `rust/checks/h4_i2c.py:170` | retained glue ABI is the unit under test | `I2c1Port` transfer function with the same arguments; all 20 traces and both RELOAD wraps stay | DIRECT |
| tick hook on `TIMER+0x24`, `rust/checks/h4_i2c.py:143` | each poll of TIM2 `CNT` spends one tick of the deadline budget | unchanged; the PAC driver polls the same counter | PROD |

## instrument-images (driver)

`rust/checks/instrument-images:1`
builds the retained H4 instrument ELF, requires the F072 production
link to overflow, builds the F072 analysis link, and runs 24 linked
scenarios. The M6 shape keeps the retained comparison green and adds
the same 16 H4 executions on the Embassy ELF, each labelled with its
ELF and backend (plan M6). Until then its count of 24 is
retained-only evidence, and `check-embassy` does not run it as an
Embassy gate.

| Hook (file:line) | ChibiOS assumption | Embassy replacement (plan §3) | Class |
| --- | --- | --- | --- |
| `build('nanovna-h4', ...)`, instrument-images `main` | the H4 ELF is the retained package | add a `nanovna-h4-embassy` build with `size-report` provenance per ELF (M0, M6) | SEAM |
| scenario loop over one H4 ELF | one backend per scenario name | run each H4 scenario per backend and print the backend in the result line (F8 split) | SEAM |



## P4: bound.py Embassy profile gap analysis

P4 sizes the single Embassy `.stack` from a static `bound.py` profile
on the P3 ELF, with every nesting level charged, plus a margin of at
least 256 B (FEASIBILITY.md:1039-1047, plan M0 and §3.1). The draft
profile is
`rust/checks/size/stack/h4-embassy.toml:1`;
this section is the gap list behind its header.

What exists today:

- `bound.py` already sums priority levels on one stack. Its
  `[stacks.msp]` model picks the deepest handler per level and adds
  one hardware frame (`nest`, or `nest_fpu` for FPU-reaching handlers)
  per preemptable level
  (`rust/checks/size/stack/bound.py:3396`).
  Putting the Thread-mode root in as the lowest level gives the
  single-MSP bound with no tool change, because Thread mode and all
  handlers share the one MSP in the plan design (§3.1).
- The retained profile
  `rust/checks/size/stack/h4.toml:415`
  evidences the CPU frame sizes that carry over unchanged: `nest` is
  36 B and `nest_fpu` is 108 B, each including `STKALIGN` padding.
- The four Embassy nesting levels and their members are already fixed
  by the priority table (plan §3.1): P6 EXTI1, EXTI2_TSC and EXTI3
  nest under P4 TIM7, under P3 DMA1_CHANNEL4 audio and USB_LP_CAN_RX0,
  under P2 TIM2, TIM4, USART1 and ADC1_2.
- `bound.py selftest` passes today, so the tool itself is not the
  blocker. `rust/run check-embassy` runs it and reports
  `PASS bound-selftest`.

What the Embassy profile still needs, in the order it blocks:

1. **An Embassy ELF plus its full-DWARF pair.** `bound.py` refuses an
   image whose DWARF has no vtables and asks for a full-DWARF build of
   the same commit, and it stops on the first root name the image does
   not contain. Every root name in the draft (for example `TIM7` and
   `DMA1_CHANNEL4`) is planned from plan §3, so the first honest P4
   run is also the first check of those spellings against the P3
   symbol table. This is the exact blocker today: no board package,
   so no ELF, so no run.
2. **Every indirect-call `[site]` entry re-derived.** The retained
   profile resolves 181 indirect sites
   (`rust/checks/size/stack/h4.toml:14`).
   None of its site entries can be copied: ChibiOS queue, USB endpoint
   and virtual-timer sites disappear with the replaced layer, Rust
   monomorphized names change with the new board crate types, and new
   sites appear in the TIM7 executor poll chain, in `embassy-usb`
   control handling and in USART1 buffering. The TIM7 poll depth is
   the load-bearing unknown (FEASIBILITY.md:618-641): until its call
   graph resolves, no number from this profile sizes anything.
3. **A PRIMASK locked set.** The retained `[interrupts] locked` regex
   names ChibiOS kernel-lock functions. Its Embassy equivalent is the
   P5 masked-section census of board and `embassy-sync` critical
   sections. The draft keeps the list empty, which is conservative
   for the `[stacks.msp]` model because that model charges total
   depth without the locked and interruptible split that the
   `[stacks.psp]` model has. Recording a P4 bound therefore also
   needs a note that deepest-frame-in-PRIMASK nesting is over-charged,
   or a small `bound.py` change to give the msp path the same split.
   That tool change is an L9 queued item, not a P4 prerequisite,
   because the error is in the safe direction.
4. **The `.stack` size itself.** The draft carries `size = 4096` only
   as the plan §3.3 ceiling. P4 replaces it with bound plus at least
   256 B, and M1 writes that number into `link_f303.x`. Any run that
   passes only because 4096 is generous proves fit, not the final
   allocation, and the exit record must say which.

So a first draft is possible without an ELF, and it is committed as
`rust/checks/size/stack/h4-embassy.toml:1`,
but a runnable profile is not. `check-embassy` therefore reports
`PASS p4-profile-parse` and `FAIL p4-stack-bound` in the same run, so
the degraded state stays visible instead of reading as progress.

**Outcome (2026-12-10, P4 lane).** The gaps above are closed for the
P3-slice ELF: the profile at
`rust/checks/size/stack/h4-embassy.toml:1`
is now measured (178 sites resolved, 0 unresolved) and
`check-embassy` runs it as `p4-stack-bound` on the ELF it builds,
passing only when the bound fits the required stack (bound + ≥256 B,
8-aligned) and the placed stack. MSP bound **2,088 B**; required
`.stack` **2,344 B** (`0x928`) for L4 to place; main SRAM free then
**10,208 B**. Two `bound.py` gaps the Embassy ELF exposed were fixed
in the tool (`clrex` classification; weak-alias handler names).
The stub-driver ICF merge that forces named site entries, the
HardFault retained-practice decision, and the re-derivation duties
at M3/M4 and M6 are recorded in the profile header; items 2–3 above
re-open then by construction (`bound.py` stops on stale entries).

## The retained `check` omission gap

Retained `check` is one line: it runs `c-source-guard`, `matrix`,
host tests, size probes, sizes and `instrument-images`
(rust/run:245).
It does not run `boot`, `transport`, `boundary`, `stack`,
`negative`, `check-headless` or `h4_i2c.py`, although every one of
those verbs and scripts exists beside it in the same file and
directory. Plan §1.3 records the same omission, and FEASIBILITY.md
F8 makes it a finding: any sentence of the form "`rust/run check`
passes end-to-end" overstates that gate
(FEASIBILITY.md:824-827).

This lane (L9) must not change retained `check` semantics, because
other lanes gate their landings on it and because plan M6 assigns the
closure to the Embassy gate. The closure shape is therefore:

- `check-embassy` names every omitted check in its own output. Today
  `negative` (storage-boundary) actually runs under it, labelled
  `RETAINED-PASS`, and the rest fail by name as not yet re-pointed.
  Nothing is silently skipped, which is the part of F8 this skeleton
  already closes.
- As each harness is re-pointed (M1 boot, M2 transport, M3
  `h4_i2c`, M4 boundary, M5 stack, M6 instrument set), its
  `check-embassy` line changes from a named failure to a real run on
  the Embassy ELF in the same commit that re-points it. At M6 the
  verb becomes the full Embassy gate the plan describes: build, size
  with provenance, P4 bound, the 16 H4 scenario executions, and the
  checks F8 lists, with production-path and intercepted results on
  separate lines.
- Retained `check` keeps its current meaning until the M7 default
  flip. Only then should anyone propose adding the omitted verbs to
  it, because that change alters what every lane's green trunk means.
- `check-headless` stays a separate verb throughout: it qualifies
  the F072 headless instrument on the retained backend, which is
  independent of every H4 Embassy milestone (plan §0 item 1).

## Evidence for this lane

Commands run in this worktree at the commits named in the lane
report; outputs are quoted there, not repeated here, so this file
cannot go stale silently. In short: `rust/run check-embassy` exits
non-zero with two tooling passes and named failures for everything
Embassy that does not exist yet, and the retained scoped gates it
runs (`c-source-guard`, `matrix`, storage-boundary) pass on a clean
tree. No fixture was regenerated, and no harness was run against an
Embassy ELF, because there is no Embassy ELF to run.
