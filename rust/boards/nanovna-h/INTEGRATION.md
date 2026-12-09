# Instrument image integration

## T13 repair images

The final integrated instrument image at `805ddb2cdecd181333042c55c52858e20a6c1eb0` (landed in `203a46a17e4d475d0dc90db27a7e8585820cf83b`) includes the console, plot and markers, UI and browser, measurement, and files. Its normal release links give the following sizes in bytes. Free SRAM is the space below the DFU words after static data and both stack reservations.

| Board | Application flash | Flash used | Aligned static SRAM | Free SRAM | Process stack reserved | Interrupt stack reserved |
|---|---:|---:|---:|---:|---:|---:|
| H (F072) | 98,304 | 125,060 | 13,520 | 416 | 1,792 | 640 |
| H4 (F303) | 145,408 | 124,044 | 37,176 | 836 | 2,304 | 640 |

H exceeds its application flash by 26,756 bytes. Its normal linker rejects the image at the saved-data boundary. Unicorn uses a separate H analysis ELF with the production code addresses and RAM layout. The normal H4 ELF links with 21,364 bytes of flash available.

All eight linked scenarios ran on each board (16 linked scenarios total). The largest observed process stack depth, including an exception or saved writer context, was 1,680 bytes on H (`script-display`) and 1,720 bytes on H4 (`script-busy`, `script-display`, and `script-display-uart`). On H4, the CDC display writer reached 1,668 bytes and the USART writer reached 1,596 bytes. The provisional static H bound at `805ddb2` reported 1,764 bytes of process stack (deepest 1,732 B; interruptible 1,696 + 68 B IRQ) and 388 bytes of interrupt stack, and is reopened for re-verification (`R46k`) rather than settled gate-grade proof after `fadc5db6` found `bound.py` at `91d052b` silently mis-resolved 7 indirect calls on H and 3 on H4 (see [INDEX.md](../../../docs/rust-port/INDEX.md)).

The following sections record earlier integration builds and the reservations in effect at the time.

## M0

The first integration commit is `7965de0` on the disposable `wt/rp-t13` branch. Its first parent is the T01 review commit `e888ed9`. It takes each module and its author tests from the commit in the table. The shared crate roots combine the module declarations. The C firmware stays at `cb6427c`. The audio wait and updated synthesizer/codec bring the branch to `f9f5428`.

| Integration order | Source | Calls made by the instrument or its adapters |
|---|---|---|
| Board, SD, FatFs | `e888ed9`, HAL `851471c`, SD `bf38e16`, interrupt wait `80f18a9` | `Board::take`, `set_audio_callback`, `SdDisk`, `MountedVolume::mount`, scoped file operations |
| Math, DSP, measurement | `ea9888c`, `945fc9f` | `SinCosTable::generate`, target accumulator `process` and `gamma`, `Measure::prepare` and `draw` |
| Formatter, console | `cb8d567`, `6f35aba` | One `fmt::format` implementation with the console parser, one persistent `Console` and `Wire`, `poll`, `dispatch`, `cancel_pending` |
| Storage, state, acquisition | `d8e7ebe`, `5178cf9`, `2df07ca` | `AppState::init`, config and slot recall, `Acquisition::block` in the audio interrupt, `sweep::loop_step` and `sweep::wait` |
| Graphics, plot, UI | `82f1088`, `083d4c9` (includes `187e480`), `6f9fa37` | Board-specific `Lcd::init`, `stream_cells`, `Plot::draw_all`, `ui::process`. The UI milestone still delegates normal-mode actions, menu drawing, keypad and browser callbacks to its unfinished host interface. |
| Files | `22af1d0` | `files::shell::{list,read,delete}`, Touchstone and calibration save/load, script execution through the console |
| Synthesizer, codec | `98d9511` initially, replaced by `f296ea86` | `Si5351::{init,set_frequency,harmonic_level}`, codec `init` and `select` on the same I²C bus |

From `rust/`, `cargo check --locked --release --target thumbv6m-none-eabi -p vna-core -p vna-drivers` at `7965de0` found ten T10 errors. The old driver used `?` on an I²C write and called `delay_us`. The driver owner's replacement at `f296ea86` passes the same target check for `vna-drivers`. The core check found nine plot errors at `083d4c9`. Eight read the former `props.sweep` field and one reads the former `props.calibration` field. The plot owner has the compiler locations.

The formatter and console carry different versions of the same formatter module. The integration takes the approved formatter body and the console's parser module declaration. The measurement and display branches carry older copies of math and the HAL respectively. The merge keeps the assigned math and HAL versions. The board owns a single 4 KiB workspace. Display cell DMA borrows its two halves and completes before SD or FatFs takes a storage lease. The board crate must export exactly one `config` symbol at the offset of `AppState::config`.

The application runs on the ChibiOS main thread. At a sweep/audio wait, it services the console, waits for the next interrupt, then rechecks the acquisition counter. A paused pass services the console and sleeps for 1 ms. After a sweep or idle pass it dispatches the stored command before processing input and drawing. A stored or executing console command blocks another read. Script-origin waits can admit interactive commands. Claiming the workspace or remote modal input cancels a pending command and returns the busy reply. Driver delays, frame drawing, flash writes and FatFs calls run to completion before the next service point.

T13 owns the composition adapters, state placement and link measurements. T06 owns the separate paused and audio wait call sites. T08b owns the storage-layout alignment and T08c owns its pending UI callbacks. The ledger's T11 whole-instrument host simulator and T16 hardware qualification have separate assignments outstanding. The M1 image will report which calls are reachable, which targets booted under emulation, ELF and map paths, and the per-target stack measurements.

## Linked instrument images

The M0 images in this table used the retained reset vector and the `instrument` feature. Flash is the span of file-backed load segments in bytes. Static SRAM includes alignment and excludes the 1,792-byte thread stack and 640-byte interrupt stack. Free SRAM is the space below the reserved DFU words after both stack reservations.

| Reachable code added | Image commit | H flash | H static SRAM | H free SRAM | H4 flash | H4 static SRAM | H4 free SRAM |
|---|---|---:|---:|---:|---:|---:|---:|
| Board startup, config and slot recall, LCD, synth, codec and SD initialization | `93f8062` | 27,268 | 11,588 | 2,348 | 27,796 | 28,692 | 9,832 |
| RF sweep, codec input switching, I²S acquisition, DSP, calibration and progress line | `0eebaa8` | 31,236 | 11,828 | 2,108 | 31,944 | 28,964 | 9,560 |
| Sweep and acquisition increment | | +3,968 | +240 | −240 | +4,148 | +272 | −272 |

On H, the startup map gives 6,012 bytes to `T13_APP`, including both measured rows and the 116-byte config object. The shared SPI workspace occupies 4,096 bytes, audio DMA occupies 384 bytes and the remaining static allocations and alignment occupy 1,096 bytes. The H program limit is 98,304 bytes at the start of storage. Neither row represents the complete application.

The builds use Rust 1.99.1, GCC Arm 8-2018-q4 and the verified C tree at `cb6427c9c20002ebe26efd55808e50daee837bce`. From the staged Rust workspace, run `cargo build --locked --release --features instrument --target thumbv6m-none-eabi -p nanovna-h` for H or use `thumbv7em-none-eabihf` and `nanovna-h4` for H4. Read each linked ELF with `checks/size-report ELF ARM_GCC_BIN --map MAP`. The ELF and its build-script map live under `~/.cache/build/nanovna-rust-port/rp-t13/{initial,early-h4,sweep}/TARGET/release/`. The two default bring-up images at `93f8062` match the corresponding `80f18a9` raw binaries byte for byte.

At `0eebaa8`, Unicorn executed both reset vectors, board initialization, USB start, I²S start and the Rust entry. The first application sleep was 500 ticks on both boards. The bring-up fixture expects 100 ticks and stops there. Full application boot, integrated transport and stack high-water measurements are open. The sweep LED pin is absent from the board interface. The current image leaves console dispatch, plot and markers, UI, measurement and file operations for the subsequent links.

## Ordered instrument links

These historical increments used the normal release linker regions, 1,792 bytes of thread stack and 640 bytes of interrupt stack on both boards. Each row gives bytes of flash, aligned static SRAM and free SRAM below the DFU reservation, in that order. Each build uses the pinned C snapshot listed above. The label is the directory under `~/.cache/build/nanovna-rust-port/rp-t13/` containing each target's map and each successful link's ELF.

| Stage | Source | Label | H flash | H static | H free | H4 flash | H4 static | H4 free |
|---|---|---|---:|---:|---:|---:|---:|---:|
| Sweep and DSP | `894dcf7` | `base50ca6c3` | 31,236 | 11,828 | 2,108 | 31,944 | 28,964 | 9,560 |
| Console and formatter | `2ff7809` | `console` | 55,284 | 11,844 | 2,092 | 56,020 | 28,988 | 9,536 |
| Console, reviewed sweep | `db52e8a` | `reviewed-console` | 55,384 | 11,844 | 2,092 | 56,132 | 28,988 | 9,536 |
| Shared instrument crate | `76416cf` | `shared` | 55,468 | 11,844 | 2,092 | 56,196 | 28,988 | 9,536 |
| Plot and markers with E9 | `5bfdf8e` | `e9-plot` | 70,724 | 13,396 | 540 | 70,912 | 37,052 | 1,472 |
| UI M0 | `822c273` | `e9-ui` | 74,384 | 13,396 | 540 | 74,560 | 37,052 | 1,472 |
| Measurement | `d8232c8` | `e9-measure` | 82,160 | 13,484 | 452 | 81,480 | 37,140 | 1,384 |
| SD shell files | `4b01874` | `e9-files` | 86,612 | 13,500 | 436 | 85,960 | 37,148 | 1,376 |
| UI M1, menu and keypad | `181b8eb` | `e9-ui-m1` | 102,240 (map) | 13,500 | 436 | 101,116 | 37,148 | 1,376 |
| R35 instrument adapter fixes | `f0db040` | `r35-f0db040` | 101,584 (map) | 13,500 | 436 | 100,872 | 37,148 | 1,376 |

The shared crate exports `load_config`, `boot` and `step` for a caller-owned application state, HAL bundle and board profile. Moving the console and sweep port there cost 84 bytes of flash on H and 64 on H4 at the same sweep pin. Both integrated images use newlib for the three memory routines. On H, `memcpy` occupies 18 bytes, `memset` 16 and `memcmp` 28.

The plot uses T08b `6b582ce` with the T08a LCD adapter. The earlier shared plot `704432e` left 28 bytes free on H. Its full-width cache produced a 60-byte SRAM overflow at the measurement step and a 68-byte overflow with the SD shell. The E9 cache gives H 512 bytes more aligned free SRAM at the plot step. Measurement uses an 88-byte static result cache on both boards. File operations borrow the existing 4 KiB workspace for scratch, FATFS and FIL.

The SD shell link includes USB/serial command dispatch, sweeps, live traces and markers, lever and touch input, measurement overlays, and SD list/read/delete commands. UI M0 at `6f9fa37` supplies its input and menu state machines.

The M1 link uses T08c `13907eb` for menu painting, keypad, and menu callbacks. Adding it costs 15,628 bytes of flash on H and 15,156 on H4. The H map ends at 0x08018f60, 3,936 bytes past the firmware region and 4,936 above the campaign's 97,304-byte gate. Only H4 produced an M1 ELF in the normal map. The H calibration slots start at 0x08018000. GUI file import/export, browser command scripts, the complete build-information string and LCD capture still need their production bindings. Both C board configurations enable the file browser, which invokes scripts by selecting a `.cmd` file. Startup initializes the card.

The H map's 13,500 static bytes include the four-byte alignment gap between `.data` and `.bss`. The two sections themselves occupy 13,496 bytes. On stable Rust, the linked H newlib memory routines occupy 94 bytes including the three EABI adapters.

### R35 instrument checks

The R35 fixes save 656 bytes of flash on H and 244 bytes on H4 against the M1 row. The H image ends at 0x08018cd0, 3,280 bytes into the saved-data region and 4,280 bytes above the campaign gate. The normal H link rejects it. H4 links with the normal layout. Its measurement sample function at 0x080093d8 occupies 90 bytes and makes no calls. The H map has one `update_frequencies` (412 bytes) and two `AppState::set_marker_index` instances (76 bytes each).

The host instrument tests boot both board profiles and drive the production sweep and console through modeled peripherals. The pinned C fixture and the Rust instrument produce matching state after recall, calibration, marker, trace and grid commands. They also produce identical binary scan data. The sweep keyword test checks the named `span` and `cw` behavior under the existing compatibility decision. The bus-failure test injects a NACK, checks the ordinary command replies, and verifies both a running sweep and the paused loop's idle wait. These checks use the host ADC, bus, flash and transport models.

### H A24 link preparation

Board commit `119d4af` provides the optional `nanovna-h/a24-storage` Cargo feature. Its linker script gives the firmware a 103,782-byte budget. The five slots and two metadata pages in the E8 A24 design occupy the top 24 KiB from 0x0801a000. The firmware budget ends 2,714 bytes before that erase-page boundary. The default H layout still starts records at 0x08018000.

The board checks the linker origin against both the HAL flash writer and the application record layout at compile time. With the legacy storage code, the A24 compile-only check reported the expected mismatch. The generated script's budget assertion accepted load extents of 103,781 and 103,782 bytes and rejected 103,783 in a host linker fixture. The default H boot ELF linked at 23,044 bytes and the H4 M1 instrument ELF at 101,116. An A24 instrument ELF requires the paired storage implementation and the owner's layout decision.

For the F072 ELF at `4b01874`, `checks/instrument_stack.py ELF` ran from reset through 1,122 audio callbacks, 84 large LCD transfers, a CDC `version` reply and a physical push input in Unicorn. The deepest thread-stack write was 1,464 bytes. Allowing 36 more bytes for an asynchronous exception and 32 for the ChibiOS v6-M return frame leaves 260 bytes of the 1,792-byte reservation on that path. The isolated audio callback reached 288 bytes on the interrupt stack. The fixture models peripheral data, interrupt delivery, elapsed time and CDC I/O. Card waits, other commands, nested handlers and physical operation require separate evidence.

A static call-graph analysis of that same `4b01874` ELF gives a 2,444-byte thread-stack bound, 652 bytes above the reservation. Its interrupt-stack bound is 388 of 640 bytes. The pre-R35 `capture` handler pushes a 1,184-byte frame even when the display adapter returns an error. Excluding that handler still gives a 1,972-byte thread path through a direct trace command, a full console output queue and the ChibiOS context switch. The R35 console checks availability before entering `capture`. The full-queue path and the integrated stack bound remain open on the R35 build. The static analysis resolved 151 indirect calls under the published assumptions. The reproduction uses `~/.cache/build/nanovna-rust-port/t13a/stack/{bound.py,assume.toml,e9-files.dis}` and the size tool's matching ELF and DWARF build. The reproduced report is `~/.cache/build/nanovna-rust-port/rp-t13/stack-4b01874-confirm.json`.

### Console and instrument stack frames after R35

The board now owns the console and wire for the life of the instrument. Console service and front-panel cancellation borrow that pair exclusively. A nested service sees the empty reference slot and returns. Boot, input processing and drawing have separate frames.

| Normal instrument build | Flash bytes | Change from R35 | Aligned static SRAM | Free SRAM |
|---|---:|---:|---:|---:|
| H linker map | 101,344 | −240 | 13,500 | 436 |
| H4 ELF | 100,700 | −172 | 37,148 | 1,376 |

The H map exceeds its normal flash region by 3,040 bytes. In the H final machine-code object passed to that link, the main frame fell from 712 to 336 bytes, console service from 328 to 120, and touch checking from 272 to 48. Boot uses 272 bytes, input processing 56 and drawing 240. On the smaller linked H control at `4b01874` with the same two changes, main, console service and touch checking use 312, 128 and 48 bytes.

Run `checks/instrument_stack.py ELF --h4 --scenario queue-full` to fill the linked CDC queue, exercise a timed kernel wait during a sweep and check the next command's reply. The fixture models expiry at ChibiOS enqueue. Use `--scenario capture --capture-unavailable` for the current LCD binding. The test requires its explicit error and subsequent version reply. With a working LCD binding, `--scenario capture` requires a complete raw pixel frame. On the normal R35 H4 instrument with the stack changes, the two runs each used 1,648 bytes of PSP and 284 bytes of MSP according to the stack paint. These measurements include startup. The full call-chain bound has a separate review.

### Boot, display flip and calibration stack frames

Relative to `67cfd13`, the normal H link uses 101,328 bytes of flash (−20) and 13,500 bytes of aligned static SRAM. The H4 ELF uses 100,484 bytes of flash (−216) and 37,148 bytes of aligned static SRAM. H exceeds its 98,304-byte code region by 3,024 bytes. Its frames are measured on the final machine-code object submitted to the linker.

The first draw now follows the return from boot. On H the boot frame drops from 272 to 152 bytes and the draw frame from 240 to 232. A menu or console flip sets the orientation immediately and queues a full redraw for the next loop draw point with the UI workspace free, including an interrupted sweep. During a menu calibration, the console service frame drops from 120 to 40 bytes and the calibration frame from 128 to 88. The deferred dispatcher has a separate 112-byte frame. Copying directly between live and stored trace slots also reduces the H4 menu callback frame from 1,704 to 128 bytes.

The H4 reset-to-command stack paint reaches 1,392 of 1,792 PSP bytes and 284 of 640 MSP bytes for `version`, unavailable `capture` and a full CDC queue. The queue run reaches a 9,999-tick kernel wait at a PSP depth of 1,072 bytes and receives the next version reply. These paths and the full F072 static call-graph bound are measured separately.

### SD directory stack and console output

The instrument streams one root entry at a time. The directory borrows its 96-byte search pattern from the object half of the existing 4 KiB workspace. File I/O retains all 2,048 bytes of scratch. The mount checks at compile time that FATFS and FIL fit in the other 1,952 bytes.

| Normal instrument build | Flash bytes | Aligned static SRAM | `SdFiles::list` frame before → after | `read` frame | `remove` frame |
|---|---:|---:|---:|---:|---:|
| H linker map | 101,200 | 13,500 | 656 → 296 | 264 → 264 | 176 → 184 |
| H4 ELF | 100,348 | 37,148 | 896 → 432 | 256 → 256 | 176 → 184 |

Run `checks/instrument_stack.py ELF --h4 --scenario sd-list` for the linked console and FAT12 test. A wildcard returns two files in directory order, a second wildcard returns no matches, then `version` replies. All 107 USB bytes match the preceding firmware. The model observes four sector reads and zero writes. On the preceding H4 firmware at `d763f37`, that transcript completed on an isolated diagnostic stack and used 1,936 bytes. The production-size stack reached a panic after transmitting the bytes. The revised H4 firmware completes the same run with both guards intact, using 1,480 of 1,792 PSP bytes and 284 of 640 MSP bytes. The normal H link is 2,896 bytes over its flash region.

### Boot display and Flip Display

After DISPON the instrument writes black to every pixel, then draws the board name and `Starting...` in the configured colors. The H4 backlight comes on after the text. The 100 ms USB disconnect now follows synthesizer startup. The text remains on screen throughout that wait and the 200 ms codec delay. Audio DMA starts next, followed by the saved orientation and the initial plot.

| Increment from `58405c5` | H flash bytes (normal map) | H4 flash bytes (linked ELF) |
|---|---:|---:|
| Starting point | 101,200 | 100,348 |
| Repaint the open menu after a deferred flip | 101,232 | 100,380 |
| Clear the full panel at LCD startup | 101,256 | 100,384 |
| Draw the title and startup message | 101,360 | 100,476 |
| Move USB and audio initialization into C's order | 101,380 | 100,488 |

Aligned static SRAM stays at 13,500 bytes on H and 37,148 bytes on H4, leaving 436 and 1,376 bytes respectively. The final H map exceeds the 98,304-byte code region by 3,076 bytes. The boot changes alone add 148 bytes on H and 108 on H4. The menu repair adds 32 bytes on each board.

| Flip implementation with the same boot changes | H PSP bound (1,792 bytes reserved) | H flash bytes | H4 flash bytes |
|---|---:|---:|---:|
| Deferred redraw, repaint an open menu | 1,716 | 101,380 | 100,488 |
| Inline menu redraw, deferred console redraw | 1,884 | 101,428 | 100,632 |
| Original inline redraw from `67cfd13` | 1,868 | 101,340 | 100,596 |

The H bound uses the normal machine code with the `h-58405c5.toml` call assumptions. All three variants resolve 152 indirect calls and yield a 388-byte MSP bound against the 640-byte reservation. From `58405c5` to the selected build, the H boot frame grows from 152 to 248 bytes and main from 336 to 344. The H4 boot frame grows from 136 to 224 bytes. The drawing frames remain 232 bytes on H and 272 on H4. The hardware startup display can be checked against C at both waits. With the default palette, the H image has 1,404 cyan and 119 white pixels. The H4 image has 2,763 cyan and 201 white pixels.
