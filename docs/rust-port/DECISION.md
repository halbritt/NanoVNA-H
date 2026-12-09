# Rust port: architecture decision memo

Status: revision 5, 2026-12-08, by the campaign lead (Cairn campaign `nanovna-rust-port`).
Revision 5a records the 1 ms board deadline for the audio wait in section 1.
Revision 1 (`76efd81c`) was rejected by independent review R01 (Gemini 4 Neon). Revision 2 (`8251a1e`) was approved with required changes by review R02; revision 3 (`0371d49`) applied them and was approved by R03. Revision 4 (`bdef7b2`) replaced the cooperative executor with one thread and blocking calls, after the first size measurements and boundary review RV-A. Review R09 approved that direction with required changes; revision 5 applies them. Section 9 lists what changed in each revision.

Baseline C source: `master@cb6427c9c20002ebe26efd55808e50daee837bce` (firmware 1.2.50 plus the four landed C fixes). Measured figures come from [BASELINE.md](BASELINE.md) at that commit. The feasibility study used `72aabdc0`; its sizes are not used here. ChibiOS file and line references are to the bundled `ChibiOS.7z`, which the build uses. The `ChibiOS` submodule is a different tree and is not used.

## 1. Decision

Port the instrument to Rust above a low hardware boundary, and keep the existing C board support below it.

- **Portable Rust core.** All instrument behavior is `no_std`, allocation-free Rust: DSP, sweep, calibration, storage formats, console protocol, Touchstone and CAL files, plot, UI, measurement modules, number formatting.
- **Rust device drivers.** Si5351, TLV320AIC3204, LCD controllers, the SD card protocol and touch are Rust, written against bus-level traits (`vna-hal`), so they run in the host harness against device models.
- **SD protocol dependency.** `vna-sd` implements the SD protocol and depends only on `vna-hal`. `vna-fatfs` depends directly on `vna-sd`, and `vna-drivers` re-exports it as `vna_drivers::sd`. This breaks the dependency cycle between `vna-core`, `vna-fatfs` and `vna-drivers` while keeping the LCD adapter's dependency on `vna-core`. Campaign decision `dep-cycle-sd-leaf` landed in T09b at `4188e4d`.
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

- Rust runs on the ChibiOS main thread and uses the blocking forms of the retained kernel and drivers, as the C application does: a thread sleep for a delay, a queue write for console output. Console input is read only in the non-blocking form (`TIME_IMMEDIATE`). A USB console write is bounded (see "Console output" below).
- The glue calls the queue functions (`ibqReadTimeout`, `obqWriteTimeout`, `iqReadTimeout`, `oqWriteTimeout`). It must not call `chnReadTimeout` or `chnWriteTimeout`: the bundled CDC and serial drivers are built without the timed channel methods, and those table entries are null (`hal_serial_usb.c:58,113-120`, `hal_serial.c:50,95-102`). A direct write to the USB queue must repeat the driver's test that the USB state is active (`hal_serial_usb.c:67-72`).
- **Waits.** A wait for an event never has the form "test, then wait for an interrupt" with interrupts enabled: an interrupt between the two steps is lost. Three forms are allowed. Nothing needs a waker, and no interrupt handler calls into a scheduler.
  - A thread sleep, then a poll of latched state (an input queue, a request word). Every UI wait and the idle wait have this form.
  - The audio wait: test the block counter that the audio interrupt updates, then wait for an interrupt, as C does (`DSP_WAIT`, `main.c:1225`). The audio interrupt is periodic, one per block (250 µs at 192 kHz), and occurs whether or not a measurement is armed (`main.c:1195-1198`). A block that completes between the test and the wait is seen at most one block late. The board bounds this wait at 1 ms with a one-shot timer, because the baseline kernel is tickless (`chconf.h:61`): if the audio clock stops, the loop still reaches its console poll, and the sweep waits as C's sweep thread does.
  - The test and the wait for an interrupt inside one PRIMASK section, with no ChibiOS call inside. A pending interrupt ends the wait although it is masked.
- **State shared with an interrupt handler** has one of two forms.
  - *Single writer.* A word of at most 32 bits has exactly one writing context, one handler or the thread. Every other context only loads it, and loads and stores are whole. A counter that a handler increments and the thread compares with its own copy has this form. A word that two contexts modify does not: thumbv6m has no exclusive load and store, so `flags |= bit` in the thread can lose a bit that a handler sets in between. C's `operation_requested` is such a word. The lever handler, the touch handler and the thread all write it (`ui.c:4081,4088`; from the thread `ui.c:4076`, `ui.c:413` and `main.c:3487`, of which only the last is under the lock). In Rust each writer gets its own word, or the word is under the lock.
  - *Lock.* Everything else is accessed inside `chSysGetStatusAndLockX` and `chSysRestoreStatusX` (`chsys.c:366-399`), from the thread or from a handler. The pair nests and restores the earlier state. On F303 it raises BASEPRI to level 2 (`chcore_v7m.h:147,290,604-621`), which masks every retained interrupt (levels 2, 3 and 6; `mcuconf.h:118,197,232,252,272` and `exti_v1.c:42-48` in `NANOVNA_STM32_F303/`).
- **No ordinary ChibiOS call inside a masked section**, whether the mask is that lock, a Rust critical section, PRIMASK or BASEPRI. An ordinary call (a thread sleep, a queue read or write) takes the kernel lock and releases it unconditionally, on both targets: `__enable_irq()` on ARMv6-M (`chcore_v6m.h:380-383`) and `__set_BASEPRI(0)` on ARMv7-M (`chcore_v7m.h:628-635`), both through `chSysUnlock` (`chsys.h:386-399`; `chThdSleep` at `chthreads.c:649-654`, the queue copy at `hal_buffers.c:82-112`). Only I-class and X-class calls are allowed inside. The glue enforces this: a glue function that makes an ordinary call first tests PRIMASK, and BASEPRI on F303, and halts if either is set (RV-A M2, R09 HIGH-2).
- The instrument loop runs on the ChibiOS main stack. The build under `rust/` raises `USE_PROCESS_STACKSIZE` and does not create the C sweep thread; E5 sets the size.
- The display and the SD card share SPI1 and its DMA channels. The SPI driver sits inside `lcd.c` today, so it becomes new code under `rust/`. It has one blocking path for both users. The display may start the transfer of one cell, render the next cell into the other half of the workspace, and then wait for the transfer, as `lcd.c` does. No transfer is in flight when the display code returns, on any path, including an early return with an error. The interface must make that true without help from the caller. Either the bus runs the render step inside one scoped call and waits for the transfer before that call returns, or the start call returns a guard that borrows the bus and the half in transfer, and the guard's drop waits for the transfer. With a guard, firmware code never forgets one. A bare start call and finish call are not enough. The shared workspace owner must hold the bus before either user runs.

### The console without a second thread

C runs the console in the main thread and the instrument in a sweep thread. The console thread parses a line and then does one of three things (`main.c:3470-3500`): it answers `err: busy` at once, it runs the command itself, or it hands the command to the sweep thread, which runs it in its loop step (`main.c:288-303`). Rust keeps the three outcomes and the same flag tests in one thread:

- A **service point** reads the input queue without blocking into the line buffer and echoes. On a complete line it applies the C dispatch rule: busy is answered there; a command that C runs in the console thread runs there; a command that C hands to the sweep thread is stored and runs in the loop step.
- The service points are the loop step and the one wait function that every delay, every UI wait and the audio wait in the core go through. No other code reads console input, and no command runs while a frame is drawn or a filesystem call is in progress.
- The wait function takes the application state by exclusive reference, so the compiler makes every caller treat the state as changed after a wait. The state has one owner and needs no lock or shared cell.

**Dispatch invariants.** C gets these from its blocked console thread. Rust must keep each one, and each is a test case.

1. *One console command at a time.* From the moment a console command is stored until it has run, and while a direct command runs, a service point does nothing: no read, no echo, no dispatch. Input stays in the transport queue. In C the console thread sleeps from the store until the sweep thread has run the command (`main.c:3488-3490`, `297-305`), and it runs a direct command itself (`main.c:3497-3498`). So no echo, prompt or other reply appears inside the output of `scan` or `touchcal` (`main.c:2587-2591`), no second command changes sweep or calibration state under a running one, and at most one console command is on the stack. The test is the origin of the command, not the function that waits. A wait reached from a UI action or from a script line is a live service point, because a script runs on the sweep thread and leaves the console thread free (`load_cmd`, `ui.c:2085-2116`, through `main.c:3508-3518`). During a script `msg 0`, under `SWEEP_UI_MODE|SWEEP_UI_BUSY`, C still runs the direct commands and `touch`, `release` and `resume`, and answers busy to the rest (`main.c:3479-3485`). The same message box reached from the console command `msg` serves nothing.
2. *One pending slot.* A stored command occupies one slot until it has run or is cancelled. Invariant 1 holds back all input meanwhile; that is C's backpressure. The loop step runs the stored command after the sweep or the idle wait and before the UI pass. When the command returns, the prompt is written (`main.c:3709`) and the service point runs once more before the UI pass, so a line that already waits is dispatched there, as C's `while (shell_function)` does (`main.c:296-305`).
3. *Cancel.* When the UI claims the instrument, a stored command is dropped, and the console writes `err: busy` and the prompt (C: `MSG_RESET`, `main.c:257-266,3490,3495-3496`). The claims are `shell_ui_claim(SWEEP_UI_BUSY)` before SD card work (`ui.c:2183`, `vna_modules/vna_browser.c:150,218`) and `shell_ui_claim(SWEEP_REMOTE_MODAL)` when a UI wait has consumed a remote touch (`ui.c:496-499`).
4. *Sweep break.* At dispatch, a command with `CMD_BREAK_SWEEP` that is not refused sets the console bit of the operation requests, whether it is stored or runs directly (`main.c:3486-3487`). The sweep ends after the current point (`main.c:1360`).

**Which waits are service points.** Every pass of a loop that waits for the lever, the touch panel or a UI time-out calls the wait function, with a delay above zero so that time also advances on the host. This includes the loops in which C spins without a sleep and relies on the higher priority of the console thread: `touch_wait_release` (`ui.c:517-520`), the outer loop of `ui_touch_draw_test` (`ui.c:630-643`), the file loop of `browser_open_file` (`vna_modules/vna_browser.c:171-194`, a CPU delay at `:188`), the brightness loop (`ui.c:1441-1456`, F303 only) and the marker drag while the marker moves (`ui.c:3936-3944`). Where C spins, the pass waits `IDLE_WAIT` except in the picture viewer, which has a 100 ms interval. A UI wait that skips the wait function is a defect: a remote `touch` or `release` could never end it.

**Picture viewer service point (`compat-viewer-wait`).** Keep `Host::wait` at the 100 ms interval in the BMP and TIFF viewer to service the console and remote touch. Pinned C spins at this call after a thread sleep caused a hang (`cb6427c`, `vna_modules/vna_browser.c:187–188`). Leave each viewer idle for at least 10 minutes on hardware, with and without console traffic, before accepting this service point.

**Browser directory count (`compat-browser-count-cap`).** Cap the adapter count at 65,535 and supply file ordinals below 65,535. The UI checks a selected ordinal at full width before it can claim the measurement reservation or reach the file adapter. Preserve file buttons already drawn on the current page. See [COMPAT.md](COMPAT.md#intended-compatibility) for the count-wrap and stale-page differences on both boards.

Delays and polls inside a driver or a bus operation are not service points and do not take the application state. The caller holds the driver and its bus exclusively, so a command dispatched there could reach the same bus in the middle of a transaction. They are plain thread sleeps or bounded polls:

- the PLL reset delay at a band change (4 ms; `si5351.c:656-659`, `nanovna.h:443,453`);
- display reset and initialization (`lcd.c:554-565`);
- SD card initialization retries (10 ms each, at most 100; `lcd.c:1474-1475,1491-1492`) and the card's token and busy polls (`lcd.c:1292-1319`);
- flash erase and programming, a busy-wait in the retained C (`NANOVNA_STM32_F072/flash.c:25-31,46-58,77-99`; the F303 file has the same code);
- the peripheral read of the `usart` pass-through, which waits up to its time-out, 200 ms by default, on each read (`main.c:2998-3009`);
- the start-up delays in `main` before the loop starts.

**Idle wait.** With no sweep due, C's loop step executes one wait-for-interrupt and continues (`main.c:293-295`). The audio interrupt ends that wait every block, so a paused C instrument runs about 4,000 loop passes each second and needs no wake-up for the lever, the touch panel or the console. Rust does not copy this. With no sweep due, the loop step calls the wait function for `IDLE_WAIT`, a thread sleep, and then continues as after a sweep. The sleep ends on the kernel timer and never on an event, so no wake-up can be lost and nothing depends on the audio interrupt: an event is latched in an input queue or a request word, and the next pass finds it at most `IDLE_WAIT` plus one pass later. Initial value: `IDLE_WAIT` = 1 ms. That is below every polling period of the C UI (2 ms debounce step, `ui.c:266`; 10 ms release poll, `ui.c:294`; 10 ms touch sampling, `ui.c:444-452`), and it gives a quarter of C's idle pass rate. On the host the same call advances virtual time by `IDLE_WAIT`. A paused instrument therefore neither spins at one instant nor skips an input: an input at time t is dispatched no later than t plus `IDLE_WAIT` plus one pass. During the sleep the ChibiOS idle thread runs. It loops without stopping the core, because `CORTEX_ENABLE_WFI_IDLE` is off (`chcore_v6m.h:104-105`, `chcore_v7m.h:113-114`). C stops the core in its paused loop, so the paused supply current can differ. It is not measured.

**Console output.** One function writes all console output. On USART1 it blocks until the bytes are queued; that always ends, because the transmitter has no flow control (`cr3` is 0, `main.c:3364`) and empties its 64-byte queue at the line rate. On USB the write is bounded:

- Each wait for a free output buffer lasts at most `CONSOLE_WRITE_TIMEOUT`. The output queue has two 64-byte buffers, one USB packet each (`halconf.h:322,332`).
- When a wait times out, the transport is marked stalled and the rest of the current reply is discarded. A reply is one echo, or the output of one command with the prompt that follows it, or one remote-display record.
- While the mark is set, a write does not wait. At the start of a reply the queue is tested: if it has a free buffer the mark is cleared and the reply is written under the bound; if not, the whole reply is discarded. The queue is also empty again after the host reconfigures the device or the bus suspends (`usbcfg.c:318-330`).
- When the USB state is not active the write returns at once and sets no mark, as in C (`hal_serial_usb.c:67-70`).

A host that is enumerated and stops reading therefore costs one pause of `CONSOLE_WRITE_TIMEOUT` for each stall episode, not one for each write. Initial value: `CONSOLE_WRITE_TIMEOUT` = 100 ms. The bound is the time the host may take to accept one packet. 100 ms is the value the C author prepared and left disabled (`halconf.h:336`). It is long for a host that reads and no longer than the UI's own waits (100 ms menu repeat, `ui.c:3101`), so one stall episode does not look like a hang. The T01 probe uses 20 ticks, 200 µs, for a one-byte echo (`rust/boards/retained/plain.rs:25` at rp-t01 `f58d57c`); that is shorter than one 1 ms USB frame and is not a design value. The host test in section 4 confirms or corrects the value.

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
8. **One cooperative executor with two `async` tasks (revisions 1 to 3).** Withdrawn on measurement. The figures are for thumbv6m in the release profile. The C figures are from the baseline `H.elf`. The Rust figures are author reports on unreviewed candidates: R09 reproduced those marked (R) and did not reproduce those marked (A), for which no probe script is committed.

   | Code | C | Rust with `async` | Rust without |
   |---|---|---|---|
   | Display driver, text and primitives (`lcd.c` part) | 2,406 B by R09's count: driver with its SPI and DMA code 1,536 B, text and primitives 870 B | 7,738 B (`6e6205e`) (A); each `async` method is 50 to 850 B larger than without | 3,684 B (`3e42c24`) (A): driver 1,434 B without SPI code, text and primitives 2,250 B |
   | Si5351 and codec drivers | 2,290 B; the tune path is 732 to 736 B | 3,130 B (`629af28`) (A); the tune path is 1,208 B | 2,408 B (`a9d09f3`) (A); the tune path is 912 B |
   | Console and formatter | 8.5 to 9 KiB in `main.o`, and 1,880 B of streams and formatter | 25,976 B, of which 2,132 B are the measurement probe, and a 2,936 B task future in RAM (`a868e72` on `wt/rp-t03`) (R). The state machine of the command handlers alone is 9,932 B | not measured |
   | Math and DSP (no `async` in either) | 2,560 B | | 2,514 B (`b5200e2`) (R) |
   | Application state (no `async` in either) | 2,218 B | | 2,278 B (`610ea19`) (R) |
   | F072 boot image on the retained C start-up, before the board methods | | 24,500 B flash, 5,800 B static RAM (R) | 23,072 B flash, 5,648 B static RAM (R) |
   | Fixed cost F with every boundary method linked, against the 24,000 B gate | | 31,128 B with the revision 3 boundary, estimated from a 32,320 B link (A) | 28,546 B in the first blocking build, from a 29,264 B link (`af7fd26` on `wt/rp-t01-a10`) (A) |

   The last two rows are from the T01 record `docs/rust-port/E1-size.md`: at rp-t01 `df98c14` for the images at `f58d57c`, and at `6b13ce0` on `wt/rp-t01-a10` for the blocking build of the whole boundary, which is not reviewed. The executor figures decided the change. Before any application code, the executor with its clock and support code costs 1,428 B of flash and 152 B of static RAM, and the deepest FatFs call on the test volume uses 440 B of stack against 256 B. With the boundary in its revision 3 form the fixed cost alone is 7,128 B above the gate, and the whole port has 1,900 B to spare. The first blocking build is 2,582 B smaller and is still 4,546 B above the gate (E1).

   An `async` display makes every function that draws a state machine, and that is most of the UI (`ui.o` is 22,558 B in C, already built for size). Review RV-A also found faults that belong to the executor and not to the boundary: the retained interrupt handlers cannot wake a task, and three scheduler mutants that lose wakeups pass the tests (M1); time is frozen inside one poll, so a time-bounded loop in a FatFs hook never ends on the host (H3); the cell overlap cannot be expressed under the borrowing rules (H4). One thread removes the executor's part of each: there is no waker to lose, a blocking call advances time, and without futures no forgotten future can leave a transfer running. Two obligations remain, and section 1 states them as rules. An event from an interrupt that is not periodic must not be awaited by "test, then wait for an interrupt" with interrupts enabled; that is the hardware form of M1. A transfer that was started must be finished on every path, including an early return, so that DMA cannot outlive the borrow of its buffer; that is the rest of H4.
9. **`async` only in the two task loops, with blocking drivers.** Raised in review R09 and rejected. The waits that must serve the console are not at the top of a task. They are deep in the UI code (the loops listed in section 1; `ui.o` is 22,558 B). To suspend there, every function on the call path must be `async`, which brings the measured cost per method back across the UI. If those waits call a blocking service point instead, that is this decision, and the `async` at the top adds nothing. The executor would stay, with its 1,428 B of flash at boot and with fault M1, because the retained interrupt handlers cannot wake a task. A task future would stay in RAM: the console task measured 2,936 B with `async` handlers (not measured with blocking handlers), and the C image leaves 176 B of RAM free on F072.

## 4. Known behavior differences: the console

Console input is seen only at service points. Between two service points there is a window in which C's console thread would have preempted the sweep thread. The windows are the stretches without a wait: the arithmetic of one sweep point, one frame redraw, and one FatFs call. Other blocking windows (section 1) are the PLL reset delay at each band change (4 ms), flash erase and programming for `save`, `saveconfig`, `clearconfig` and the matching menu items (a busy-wait in C as well, duration unmeasured), and the `usart` pass-through (its time-out, 200 ms by default, on each read from the peripheral).

**R08c revision note.** During an SD mount, pinned C at `cb6427c` tries ACMD41 up to 100 times, with 10 ms between failed attempts. Each attempt can spend 500 ms waiting for CMD55 readiness and another 500 ms waiting for ACMD41 readiness (`lcd.c:1383–1391,1461–1475`). A card that answers CMD0 and CMD8 and then holds MISO low consumes about 51 s in the retry loop (100 × 500 ms + 99 × 10 ms). If the card clears both busy windows just before they expire and all attempts fail, the wait is about 101 s. FatFs tries initialization again on later mount attempts while the drive reports `STA_NOINIT` (`FatFs/ff.c:3449–3467`). On an initialized card, a multiblock read can spend about 1.1 s in a failed data-token wait and the CMD18 and CMD12 busy waits (`lcd.c:1321–1326,1389,1555–1562`). These times are derived from the source. Rust keeps the C retry and timeout limits without an aggregate mount deadline. During the mount only the calling thread waits in C, and the single instrument thread waits in Rust.

- **Latency.** Echo, busy replies and the commands that C runs in the console thread are immediate in C. In Rust they happen at the next service point. With the sweep paused, that is at most `IDLE_WAIT` (1 ms) away.
- **USB.** The retained stack keeps answering at interrupt level. When its 64-byte receive buffer is full the device stops accepting data and the host waits; nothing is dropped.
- **Serial console (USART1).** The receive queue holds 64 bytes, which is one full command line, and there is no flow control. Bytes beyond that which arrive inside one window are dropped. In C the console thread drains the queue at once.
- **Filesystem calls.** A command that arrives during a FatFs call is dispatched after the call returns, against the state at that time. In C it is dispatched during the call and gets `err: busy`.
- **Modal UI waits** go through the wait function, so the busy reply comes within one wait step, in the same states as in C. A stored command is cancelled with `err: busy` when the UI claims the instrument, and a wait inside a console command serves nothing, both as in C (section 1, dispatch invariants).
- **Reply output on USB (deliberate difference).** C writes with an infinite time-out (`USB_WRITE_TIMEOUT`, `hal_serial_usb.c:29-30,67-72`; the override at `halconf.h:336` is commented out) and never drops output. A blocked writer continues only when the host takes a packet, or when the host reconfigures the device or the bus suspends, which reset the queues. A bus reset alone does nothing (`usbcfg.c:314-330`). On the console thread C writes the echo, the prompt, `err: busy`, the 21 direct commands of the 47, and in UI mode 12 more (`CMD_RUN_IN_UI`). A host that is enumerated but does not read stalls only the console there; sweep, display, touch and lever continue. On the sweep thread C writes the replies of stored commands and the remote-display records (`main.c:3014-3023`). There the whole instrument stalls for as long as the host does not read. With one thread, an unbounded write would stall the instrument on any output, the echo included. Rust therefore bounds the write and discards output after a time-out (section 1, "Console output"). A host that stops reading for longer than `CONSOLE_WRITE_TIMEOUT` gets a reply that is cut short or missing, where C delivers it late. The instrument pauses once for each stall episode, where C stalls the console or the instrument without limit. This needs a row in `COMPAT.md`, and a host test with a host that does not read and a host that reads slowly, below and above the bound.
- **Reply output on USART1.** There is no flow control and no stall (section 1). A write takes the time of the line rate: 64 bytes take 2.1 s at 300 baud, the lowest rate that `usart_cfg` accepts (`main.c:2994`). In C only the writing thread waits. In Rust the instrument waits.

`COMPAT.md` classifies these windows and the verification contract tests them.

## 5. Numerics

- C is built with `-ffast-math -fsingle-precision-constant` on both targets. GCC may reassociate and replace divisions. Bit-exactness against C is therefore not the general rule for float chains on either target.
- Exact where exactness is derivable: per-block integer sums on both targets (C's signed `/16` rounds toward zero); the F072 float accumulators, which C updates inside the audio interrupt with one conversion and one add per block (Rust mirrors this); F303 integer accumulators; checksums; storage bytes; accept and reject decisions.
- Float chains (gamma, calibration, interpolation, FFT) on both targets are judged against an independent higher-precision reference with a derived bound. The verification owner sets the bound before seeing Rust results and states C's own error against the same reference.
- Expected outputs come from C execution, captures or independent oracles. They are never regenerated from Rust.
- The existing host tests build selected F072 files with per-test stubs. Nothing builds the F303 configuration on the host today. The reference oracle (T02) states its real scope per subject.
- `VERIFICATION.md` (T02) holds the bounds, including near-zero references and the noise floor, the negative control for each critical check, and the audit of the study's gamma probe (`test_arm.py` asserts no bound and normalizes differently from the report).

## 6. Simulation

- **Host instrument simulator** (`vna-sim`). Production Rust runs unchanged above `vna-hal` against models: synthesizer and codec feeding sample blocks from a device-under-test model, display framebuffer, SD block device with FAT and exFAT images, flash, CDC and UART pipes, buttons and touch, and virtual time. Blocking calls advance virtual time and run the device models. For one set of inputs at fixed virtual times a run is one deterministic sequence: there is no scheduler and no interleaving to choose. Against revision 3, runs with different task interleavings are gone, because the firmware no longer has any. Filesystem calls now run with advancing time, which the frozen time base of revision 3 did not allow (RV-A H3). The simulator delivers the effects of interrupts (audio blocks, input edges, console bytes) only inside blocking calls. It does not preempt the thread between two instructions, so it cannot find a fault in state shared with an interrupt handler; the rules in section 1, the target-function execution below and the hardware checks cover that. It covers sweeps, calibration, console sessions with input arriving at chosen virtual times, a host that does not read or reads slowly, UI flows, file export and import, and fault injection. It does not model RF accuracy, USB enumeration or real interrupt timing.
- **Target-function execution** under Unicorn for both ABIs: numerics and code generation of selected functions, exact comparison with the C images, stack depth and instruction counts.
- **Not simulated:** the retained C board support. Its evidence is unchanged source with field history, the link-time assertions, and hardware checks.
- **Whole-MCU emulation** (E4) only if a named scenario needs it. No emulator is installed on the build host.

## 7. Budgets and experiments

F072 flash, bytes, from the C map: retained C is 22,495 (startup 800, kernel 1,429, HAL with the serial console 2,332, USB 3,926, FatFs 5,918, libgcc 5,828, newlib 104, `hardware.o` 2,158). The C being replaced is 73,873, including the SPI and DMA driver inside `lcd.o`, which moves into the fixed part. Linker fill is 36. The window is 98,304, so the whole port has 1,900 B more than C uses today. Rust must be about as dense as C.

| ID | Question | Gate |
|---|---|---|
| E1 | F072 fixed cost F: retained C, FFI glue, SPI and DMA driver. Also: one arithmetic runtime only (no second float or division runtime; the `mem*` routines come from newlib as in C) | F ≤ 24,000 B. Above that, reopen. Open and not met. T01 results (section 3, item 8): the boot image before the board methods is 24,500 B with the executor and 23,072 B with a blocking entry. With every boundary method F is 31,128 B for revision 3 and 28,546 B for the first blocking build, which is 4,546 B above the gate. Both are author reports, not reviewed. |
| E5 | F072 RAM: one main stack (C reserves 1,184 B for the sweep thread, which is a 1,024 B stack and 160 B of thread context, and 640 B for main; `BASELINE.md:67,76`), worst call depth (a modal UI wait that runs a console command; a sweep whose audio wait runs a direct console command; FatFs under a UI or console command), the exception stack with nested interrupts (T01 measured 328 B; C reserves 256 B, `BASELINE.md:66`), the idle thread area, overflow strategy, DFU magic slot kept clear (16 B at `0x20003FF0`, which leaves 16,368 B). The risk is lower than under revision 3: the task futures are gone (2,936 B for the console alone), and T01 measured 152 B less static RAM and a FatFs depth of 256 B against 440 B. R09 estimates the added depth of a command that runs inside a wait at 300 to 500 B. T01's fixture, a console file command inside a modal wait, uses 1,296 B of process stack (`6b13ce0` on `wt/rp-t01-a10`, author report). The production UI and console are not in that image. | Static data and measured worst stacks ≤ 16,368 B with ≥ 128 B margin. |
| E7 | Is `async` the size cost? Synchronous variants of the Si5351 and codec drivers and of the display driver, with the same arithmetic, tables and tests | Done (section 3, item 8); the Rust figures are author reports that R09 did not reproduce. Without `async` the synthesizer and codec drivers shrink by 23% to 1.05 times C, and the display code by 52%. The display driver itself is then about 1.1 times its C (1,434 B against about 1,300 B, which is the C driver less about 236 B of SPI and DMA code). The display text and primitives are about 2.6 times their C (2,250 B against 870 B) for reasons that are not `async`, and need a density pass. |
| E6 | Whole-image projection, first when at least 8 KiB of C code has a linked Rust replacement in the F072 image, then at every integration. Code and constant data are counted separately. `projected = F + ported Rust + unported C code × measured code ratio + unported C constant data` | projected ≤ 97,304 B (1,000 B reserve). Above: first the stable levers (no `core::fmt`, fewer generic instances, no duplicate runtime), then the standard library built with immediate-abort panics on a pinned nightly, then escalate to the owner with options (named modules stay in C on F072, or a scope decision). |
| E2 | Audio interrupt path on thumbv6m including the float adds: exact accumulators, instruction count against 250 µs at 48 MHz | Within 10% of C's instruction count; above that, tune (per-crate optimization level, hand tuning) before acceptance. Hard limit: worst case ≤ 150 µs. |
| E4 | Whole-MCU emulation | See section 6. |

E3 (register-level F303 I2S in Rust) is withdrawn with the pure-Rust board crates.

## 8. Process

- **Review rule.** A reviewer must be a different underlying model from every model that authored the scope. Approval is bound to a commit and a path scope. Later semantic changes need renewed review. This covers firmware, tests and oracles, fixtures, simulator code, build logic, C glue, linker scripts, integration and conflict resolution, the design documents, and the lead's own edits. `INDEX.md` is a status record the lead keeps current on `master`; it is not a reviewed scope.
- **Review before landing.** From revision 2 on, a change is reviewed at a pinned commit on its worktree branch and lands with `git-land` only when its HEAD is fully covered by approvals. A branch awaiting review is not yet ready, so it does not conflict with the rule against leaving finished work unmerged. Commits that landed before this revision (workspace skeleton, boundary, baseline, inventory, first storage port) are reviewed where they are and fixed forward.
- **Interfaces.** Changes to `vna-hal` need the lead's agreement and a review before dependents build on them.
- **Toolchains.** Rust 1.99.1 stable pinned in `rust/rust-toolchain.toml`, `Cargo.lock` committed, `--locked`. GCC Arm Embedded 8-2018-q4 for all C. A nightly toolchain only through the E6 gate, pinned by date.
- **Hardware.** One NanoVNA-H (F072, serial 400). The owner's approval covers the C candidate window only. Every hardware check is BLOCKED until a Rust flashing approval exists; F303 hardware checks are BLOCKED until a board exists. Interrupt priorities stay as the retained C sets them. On F072 the audio DMA interrupt is at the lowest level, 3, below the timer and USART1 interrupts at 2. The ADC watchdog, EXTI and USB interrupts are at 3 as well (`adc_v1.c:40`, `exti_v1.c:117-125` and `mcuconf.h:132,178,217,238,261` in `NANOVNA_STM32_F072/`). On F303 the ADC interrupt is at 2 and EXTI at 6. `vna-hal` and `ARCHITECTURE.md` must say this and not promise the highest priority. Worst-case service time, missed halves and stack high-water are hardware measurements for the handoff.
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
| One cooperative executor, two `async` tasks | Code with `async` measured at 1.4 to 3.2 times the C it replaces on thumbv6m, against 1,900 B of headroom; without it the synthesizer and codec drivers are at 1.05 times C and the display driver at about 1.1 times (section 3, item 8) | One thread, blocking calls |
| Glue uses only non-blocking forms; the executor polls readiness | The retained handlers cannot wake tasks; lost wakeups were untested (RV-A M1) | Blocking forms on the main thread; no wakers |
| Blocking SPI path beside the asynchronous display path | Two paths on one bus, and the cell overlap could not be expressed (RV-A H3, H4) | One blocking path; start and finish calls for the cell overlap |
| The console is a task | A task future of 2,936 B, and the console could not answer during modal waits without sharing state | Service points with the C dispatch rule; the state has one owner |
| Section 4 covered filesystem calls only | One thread adds latency windows | Section 4 lists every console difference |
| E1 "libgcc supplies every `__aeabi_*`" | The `mem*` aliases come from newlib in C too | One arithmetic runtime (ledger `e1-arithmetic-rule`) |

Changes from revision 4. Review R09 (record `e6252c51` v1; reviewer Gemini 4 Neon, agent-3621) approved revision 4 at `bdef7b2` with required changes. The direction is unchanged.

| R09 finding | Revision 5 |
|---|---|
| HIGH-1: the service points lacked C dispatch invariants | Section 1: four dispatch invariants, the list of waits that are and are not service points, the idle wait with `IDLE_WAIT` |
| HIGH-2: the rule for state shared with interrupts was too narrow | Section 1: single-writer words or the lock; no ordinary ChibiOS call inside a masked section on either target; the glue checks it |
| MEDIUM-1: an infinite USB write stalls a one-thread instrument | Section 1 "Console output" and section 4: bounded USB write with `CONSOLE_WRITE_TIMEOUT`, as a deliberate difference; the other blocking operations are listed |
| MEDIUM-2: "removed by construction" overstated | Sections 1 and 3: the wait rule and the transfer rule that remain; item 9 rejects `async` in the task loops only |
| LOW-1: measurement precision | Section 3 item 8, section 6, E5 and E7: corrected C display figures, console commit and probe share, reproduced and unreproduced figures marked, simulator limits |
| Evidence after the review pin | Section 3 item 8, E1 and E5: the T01 boot and fixed-cost measurements, and the first blocking build of the whole boundary, which misses the E1 gate |
| Found while the findings were checked | Section 1: the bundled drivers have no timed channel methods; the idle thread does not stop the core. Section 8: on F072 the ADC interrupt is at level 3, not above the audio interrupt. Section 3: `ui.o` is 22,558 B (revision 4 gave it in the wrong unit). E5: the gate is 16,368 B, the RAM below the DFU slot |
