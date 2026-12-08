# Firmware boundary and execution

`rust/run check` tests the host crates and links each board. The core, HAL traits and device drivers are allocation-free `no_std` crates. The simulator uses the caller-supplied elapsed virtual time.

## Hardware boundary

`vna-hal/src/lib.rs` describes bus operations. A driver supplies an unshifted seven-bit I²C address. One SPI owner selects the display or SD card, selects a clock for that operation and returns a guard for the whole transaction. SD initialization can clock the bus with both selects high. A guard spans all command, response and data phases, including waits. GPIO configuration, ADC channel sampling, RTC calendar access, flash page erase, halfword programming and CDC partial reads/writes are independent contracts. A nonempty CDC write waits for capacity and returns the accepted prefix. The caller retains the rest.

An LCD method releases chip select and finishes its DMA before it returns. The cell pipeline uses `transfer_while` to start one transfer before rendering into the other half and to join it afterwards. Buffer-taking methods receive a slice, including the scratch half during a filesystem lease.

FatFs holds the same SPI bus by exclusive borrow throughout a synchronous filesystem call. Its callbacks use bounded blocking transfers. Acquisition waits for trailing display DMA and wire completion, reports timeout on expiry, and rejects a logically open selection. Releasing the selection cancels its DMA and deasserts chip select. Interrupts including audio can run during this call. The two cooperative tasks resume after it returns.

Both boards deliver 48 interleaved reference/measurement pairs per DMA half at 192 kHz. The retained C configuration sets audio DMA priority. On F072, TIM2 and USART1 use priority 2 and can preempt priority-3 audio. ADC1_COMP and USB also use priority 3. An active equal-priority handler can delay audio entry. Time spent with interrupts masked also delays entry. The interrupt calls the sample sink while it holds that half. It performs the time-critical reduction before returning the buffer to DMA. A sequence and an overrun flag carry discontinuities across the boundary. Only a reduced result or notification goes to a task. The single-consumer IRQ mailbox retains the latest value. A consumer that needs every block must check sequence continuity.

The board adapters enforce addresses, alignment and peripheral access. The flash interface lends bytes in the saved-data window for in-place checksum validation. An aligned address yields a word-aligned slice on hardware and in the simulator. Its shared borrow excludes erase/program until validation finishes. Copying reads use the same view. `vna-hal/src/board.rs` records LCD controllers, dimensions, flash slot/config layout, maximum points and enabled options from `nanovna.h`, `hardware.h` and the two FatFs configurations.

| Operation | Baseline C locator |
|---|---|
| I²C write and repeated-start read, NACK and timeout | `si5351.c:101`, `tlv320aic3204.c:346`, `hardware.c:40` |
| SPI selection, panel identification and receive speeds, fill, cell DMA | `lcd.c:43`, `lcd.c:387`, `lcd.c:413`, `lcd.c:593`, `lcd.c:695` |
| SD SPI initialization and block traffic | `lcd.c:1441`, `FatFs/diskio.h` |
| GPIO drive/high impedance and ADC sampling | `ui.c` touch_measure_y/touch_measure_x (lines 350 and 366), `hardware.c:30` |
| Buttons/lever edge with timestamp | `hardware.c:103`, `ui.c` input handling |
| DMA audio half notification and sample order | `main.c:1187`, `dsp.c:144`, `nanovna.h:133` |
| Flash page erase, program and read | `hardware.h:175`, `data_storage.c:66` |
| USB CDC partial traffic, baud and connection reset | `usbcfg.c:20`, `main.c:597`, `main.c:3318`, `main.c:3330` |
| RTC calendar, DAC code or backlight | `hardware.c:51`, `hardware.c:62`, `nanovna.h:44` |
| Reset, DFU, idle and three UID words | `main.c:294`, `main.c:645`, `usbcfg.c:215` |
| Time and submillisecond delay | `chconf.h:51`, `nanovna.h:436` |

## Scheduling and shared storage

`vna_core::runtime::Scheduler::step` polls sweep/UI then console once each. Both futures remain pinned by their caller on the ChibiOS main thread process stack (PSP). Handlers run on the separate exception stack (MSP). A completed task is removed. A timebase or IRQ wakes the aggregate board waker, which schedules another pass. The host calls the same step explicitly, in the same order. It advances the same monotonic microsecond clock (10 µs target resolution) using a supplied delta. Clock registration and time advancement use a critical section so a tick cannot fall between testing the deadline and registering its waker.

`Workspace` owns two contiguous, word-aligned 2 KiB halves. Display can borrow both halves independently, render the next cell while DMA owns the previous one, or borrow the full pair. The board capability derives the byte count from the C RGB565 cell dimensions. A storage lease takes exclusive access to it, reserves the second half for the volume and file, and leaves the first half for I/O or modal drawing. The file owner must retain the lease across waits and until FatFs detaches the volume, including on close errors. The FFI adapter must give any C pointer that survives a Rust call static backing, or confine the complete mount/detach interval to a non-escaping call. Forgetting a future or a guard is safe Rust, so a DMA driver can use board-owned staging or move an exclusively owned static buffer into the controller until completion. A borrowed stack slice cannot be the target of DMA that might outlive the borrow.

## Board memory

All entries are bytes. The stack reservation is a design budget for boot and measurement. USB PMA is dedicated peripheral memory. DMA buffers must live in main SRAM, including on H4.

| Resource | NanoVNA-H (F072) | NanoVNA-H4 (F303) |
|---|---:|---:|
| Application flash from 0x08000000 | 98,304 | 145,408 |
| Saved data start | 0x08018000 | 0x08023800 |
| Saved data bytes | 32,768 | 116,736 |
| Main SRAM | 16,384 | 40,960 |
| Separate CCM RAM | 0 | 8,192 |
| Main thread PSP | 1,792 | 1,792 |
| Exception MSP | 640 | 640 |
| DFU reservation at top of SRAM | 16 | 4 |
| Main SRAM available after stack and DFU reservations | 13,936 | 38,524 |
| Shared display/FatFs workspace within that allowance | 4,096 | 4,096 |
| Double-buffered stereo audio within that allowance | 384 | 384 |

Application flash limits follow the first saved slot in `hardware.h`, not the empty H4 linker section. The smaller image links for `thumbv6m-none-eabi`; H4 uses `thumbv7em-none-eabihf`. Source limits are in `NANOVNA_STM32_F{072,303}/*ld` and `hardware.h:175`.

## Retained board support and ABI

Cargo builds ChibiOS from the shipped archive and uses the C target's compiler options, vector table, board initialization, interrupt handlers, USB descriptors and FatFs configuration. `rust/backend/Makefile` replaces the application translation units. The two board packages share `rust/boards/retained.rs`. Their previous pure-Rust bins are available under the non-default `pure-rust-prototype` feature.

All cross-language functions use the target C ABI, little-endian ILP32, with soft-float on H and hard-float on H4. No Rust enum or trait object is passed to C except the explicitly represented one-byte FatFs result. The C compiler checks its size along with the sector size, sector address width, configuration size and retained-reader offsets. A panic disables maskable interrupts and halts, including inside a callback. Application threads allocate no heap.

| Symbols or family | Owner, lifetime and execution |
|---|---|
| `main` → `vna_rust_main` | ChibiOS initializes once on the main thread. Rust takes the peripheral singleton and the aligned 4 KiB `spi_buffer`. The entry never returns. |
| `config` | Exported 116-byte, word-aligned Rust object. C reads mode at byte 20 and battery offset at 24. Bring-up seeds those two fields from C defaults. Installation of the complete persisted configuration belongs to application integration. |
| `i2s_lld_serve_rx_interrupt`, `vna_audio_copy` | C owns both 96-halfword DMA buffers and copies a completed half synchronously into an IRQ-local Rust block. It checks the DMA position and completion/error flags. The registered Rust callback borrows only that copy, runs in the audio IRQ and receives a discontinuity after a dropped half. Repeated wrap during prolonged IRQ starvation needs hardware measurement. |
| `handle_button_interrupt`, `handle_touch_interrupt`, `vna_touch_mask` | Rising lever EXTI events and first-hit touch events enter a four-entry timestamped ring. Overflow is reported. The IRQ masks the ADC watchdog before enqueuing. The task explicitly rearms it. |
| `disk_initialize/status/read/write/ioctl`, `get_fattime`, `vna_in_thread`, `rtc_get_FAT` | `disk::with_disk` lends one card adapter and the same SPI owner during a synchronous FatFs call. Callbacks reject reentry, interrupt context and missing media. Sector buffers cover exactly `count × 512` bytes and expire on return. Both configurations use only CTRL_SYNC. T09 supplies card protocol and the safe mount/file wrapper. |
| `vna_ticks/arm_alarm/timer_ready/io_ready/stack_guards` | The 100 kHz retained TIM2 supplies wrapping ticks. The virtual alarm uses the ChibiOS timer queue. Tasks recheck elapsed deadlines, registered stream readiness and wake flags with IRQs masked before WFI. I²C and SPI status also get a bounded retry alarm. |
| `vna_cdc_connected/stream_read/stream_write/uart_clock/uart_baud` | Exclusive transport handles use `TIME_IMMEDIATE` for all stream transfers. Only the accepted bytes change hands. C releases the slice before returning. Mode changes can reset CDC or both USART queues. USB disconnection completes a waiting nonempty request with an error. |
| `vna_spi_{init,select,start,poll,copy,cancel,release}` | Extracted C SPI1 setup follows `lcd.c`. RX/TX DMA channels use separate static 32-byte staging arrays. CPU copies at submission/completion prevent a forgotten future from exposing caller memory to DMA. Cancellation stops the channels. Async and blocking operations use the same selection, clock and timeout. The first chunk can overlap rendering. Sustained full-cell overlap is a separate throughput measurement. |
| `vna_i2c_{status,command,tx,rx,clear,abort}` | One Rust handle owns the transaction. The retained clock setup is reused. Rust polls register steps with timeout, handles NACK/error, repeated START and 255-byte reload chunks. Cancellation resets the controller for reuse. No caller pointer crosses this seam. |
| `vna_gpio_{mode,set,get}`, `vna_adc_sample/watchdog/dac` | Typed pins exclude SPI chip selects. Numeric channels are checked by the Rust adapter. The separate vbat operation preserves the signed offset, five-second cache and absent-battery result. The retained ADC re-arms an active touch watchdog after sampling. The DAC checks the 12-bit limit. |
| `rtc_get_tr_bin/dr_bin`, `rtc_set_time/get_cal`, `vna_rtc_{trim,output,set_output,backup,save}` | The RTC handle reads time before date, validates Gregorian dates through 2099, encodes BCD for writes, and checks trim and five backup-word limits. |
| `flash_erase_pages`, `vna_flash_program` | The same handle lends both saved-record and full-device dump slices. Erase and program need its exclusive borrow and validate the saved-data bounds. The raw halfword primitive omits the original helper's implicit erase so separately written chunks survive. Identical halfwords are skipped. A different value requires an erased 0xffff halfword. A failed program can leave an already-written prefix. |
| `vna_reset/dfu` | Diverging system operations. H retains the magic-word reboot and lever check in `board.c`. H4 quiesces DMA, peripherals and interrupt sources before calling the original ROM jump. Physical DFU behavior awaits board authorization. |

The board keeps live clock sampling safe in interrupt context. Reading the wrapping 100 kHz counter updates only its epoch under PRIMASK. Task wake callbacks run from main. Within a Rust critical section the C readiness readers inspect registers, queue fields and flags. C wrappers that take ChibiOS locks check the CPU mask first and halt on a nested call. The reset smoke exercises this guard on each target.

The shared linker rules bound flash load data below the first saved slot, and limit all main SRAM sections including the unused heap span below the reserved DFU address. Stack areas are NOLOAD. Original ChibiOS startup paints them with 0x55555555. The scheduler checks the bottom word of each stack. Neither core implements MSPLIM. The sentinel detects exhaustion after a return to the executor and cannot contain an overflow that has already corrupted memory. The idle thread's working area is counted separately within static RAM.

`rust/run negative` inserts a real oversized load section in both images. `rust/run boot` executes both reset vectors and C initialization into the first Rust pulse. It scripts register-ready bits and elapsed ChibiOS boot sleeps, then advances the retained TIM2 counter. It preserves and checks the reserved DFU words. Physical timing, IRQ entry and return, USB enumeration, RF behavior and DFU remain bench checks.

The linked F072 boundary, blocking-loop comparison, stack observations and full-port budgets are recorded in [E1 and E5 measurements](E1-size.md).
