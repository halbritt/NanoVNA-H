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
| USB CDC partial traffic and connection state | `usbcfg.c:20`, `main.c:597`, `main.c:3326` |
| RTC calendar, DAC code or backlight | `hardware.c:51`, `hardware.c:62`, `nanovna.h:44` |
| Reset, DFU, idle and three UID words | `main.c:294`, `main.c:645`, `usbcfg.c:215` |
| Time and submillisecond delay | `chconf.h:51`, `nanovna.h:436` |

## Scheduling and shared storage

`vna_core::runtime::Scheduler::step` polls sweep/UI then console once each. Both futures remain pinned by their caller and share one CPU stack with interrupts. A completed task is removed. A timebase or IRQ wakes the aggregate board waker, which schedules another pass. The host calls the same step explicitly, in the same order. It advances the same monotonic microsecond clock (10 µs target resolution) using a supplied delta. Clock registration and time advancement use a critical section so a tick cannot fall between testing the deadline and registering its waker.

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
| Single stack reservation | 2,048 | 4,096 |
| Main SRAM available to statics after stack | 14,336 | 36,864 |
| Shared display/FatFs workspace within that allowance | 4,096 | 4,096 |
| Double-buffered stereo audio within that allowance | 384 | 384 |

Application flash limits follow the first saved slot in `hardware.h`, not the empty H4 linker section. The smaller image links for `thumbv6m-none-eabi`; H4 uses `thumbv7em-none-eabihf`. Source limits are in `NANOVNA_STM32_F{072,303}/*ld` and `hardware.h:175`.

## Unsafe code

Portable core, simulator, HAL and driver crates forbid unsafe Rust. Board crates can use it for startup, MMIO, wakers, interrupt vectors and DMA ownership with local invariants. The FatFs crate owns its C ABI, pointer lifetimes and filesystem globals. Third-party runtime/PAC code owns its internal unsafe operations. Device models and application code use safe interfaces.

## Reset and timing

Each chip's PAC supplies the device vector table. Cortex-M runtime installs the initial SP, enables the FPU for the H4 hard-float ABI, copies initialized data and clears BSS. Both boards switch to HSI before configuring the PLL. H runs at 48 MHz from (8 MHz HSI / 2) × 12 and enables HSI48 for USB. H4 runs at 72 MHz from 8 MHz HSE × 9, with APB1 / 2, undivided APB2 and USB PLL / 1.5. RCC and FLASH setup follows the respective `mcuconf.h` and the bundled ChibiOS `stm32_clock_init`. RTC oscillator selection belongs to the RTC driver.

TIM2 runs freely at 1 MHz. A compare interrupt wakes the earliest absolute deadline, with a periodic sample by 2³⁰ µs to extend the counter through wrap. The compare setup rechecks CNT after writing CCR1, so a deadline that passed during setup still generates a wake. The idle thread uses SEV/WFE. The shared waker contains no pointer to task state. A wake immediately before sleep remains latched. The boot tasks exchange a 1 ms pulse and publish the sequence to the debugger symbol `BOOT_HEARTBEAT`.

The downward-growing MSP occupies the bottom of SRAM. Its initial top is 0x20000800 on H and 0x20001000 on H4. Statics start above it, so a stack overrun crosses below SRAM before it can overwrite them. The linker bounds the statics independently. Startup paints the reserved stack with 0xcccccccc for bench high-water checks. Both cores lack an architectural MSPLIM register. Stack painting is diagnostic and cannot recover execution after overflow. Panic disables interrupts and halts. No application allocator is linked.

`rust/run boot` starts from each real reset vector, scripts oscillator-ready and mux-status responses, and calls the linked TIM2 vector. It checks C-derived RCC/FLASH register values, the compare at 1,000 µs and the first updated heartbeat. Peripheral readiness, automatic exception entry, oscillator frequency, physical latency and stack high-water remain bench checks. `rust/run negative` exercises both storage boundaries with loadable sections.

Inventory reconciliation at T03's `bac4c4b` adds the USART baud and byte pipe (`main.c:3301`), RTC trim/512 Hz output/backup words (`hardware.h:118`, `hardware.h:132`), touch watchdog edges (`NANOVNA_STM32_F072/adc_v1.c:125`) and a read-only view of executable flash for SD firmware export (`ui.c` firmware save handler). The analog watchdog reuses the input event source. The program view has no mutation API. These are campaign amendment A8.
