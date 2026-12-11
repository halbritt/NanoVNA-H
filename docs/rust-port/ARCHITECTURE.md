# Firmware boundary and execution

`rust/run check` tests the host crates and links each board. Since the M7 flip it runs the retained sequence first and the Embassy H4 gate (`rust/run check-embassy`) after it, so the offline H4 default is the Embassy board and the retained board is checked beside it as the shipping fallback. The core, HAL traits and device drivers are allocation-free `no_std` crates. The host clock advances during blocking delays, SPI transfers and a paused service pass. The R11c HAL is pinned at `851471c`. The board code and simulator implement that interface on the F072 and F303.

## H4 Embassy board (offline default since M7)

The Embassy board in `rust/boards/nanovna-h4-embassy/` implements the same HAL boundary below with no ChibiOS in the link. It runs one thread-mode instrument loop on a single MSP stack at the bottom of SRAM, because Embassy tasks on the TIM7 interrupt executor only move USB and USART bytes through rings and never touch application state. Its placed stack is 3,608 B over a 3,352 B static bound, and its linked flash is 137,968 B under the 139,584 B ceiling. The retained board support section below still describes the retained H and H4 builds exactly, because they stay buildable and green until M8 passes on hardware and are retired only in M9. Link-map provenance is gated in `check-embassy`, so an Embassy ELF with a retained-backend object in its map fails by name and the pinned FatFs archive is recorded beside the ELF.

## Hardware boundary

`vna-hal/src/lib.rs` describes bus operations. A driver supplies an unshifted seven-bit I²C address. One SPI owner selects the display or SD card, selects a clock for that operation and returns a guard for the whole transaction. SD initialization can clock the bus with both selects high. A guard spans all command, response and data phases, including waits. GPIO configuration, ADC channel sampling, RTC calendar access, flash page erase, halfword programming and CDC partial reads/writes are independent contracts. CDC writes and UART reads and writes take a timeout in 10 µs ticks and return the accepted prefix. Zero ticks probe available capacity. USB reset, suspend and configuration increment a wrapping counter. The console checks it between service passes and discards stale session state. The bring-up echo uses a 100 ms first-write timeout and probes immediately while stalled.

`start_write` keeps the source borrowed while the callback renders the other cell. Every operation returns after both DMA channels release memory, the last bit shifts out and RX drains. Dropping a guard joins the wire before raising chip select. A timeout stops DMA and latches a fault. The holder can inspect `faulted()` under chip select. Later reads and in-place transfers return idle-line bytes (0xff), and each render callback still runs once. The bus owner clears the latch at the command boundary. I²C similarly records the first NACK, timeout or bus error. Every public driver operation and raw console command clears the I²C latch before returning because the codec and synthesizer share the port.

`vna-sd` owns the SD protocol driver and depends only on `vna-hal`. `vna-fatfs` depends directly on `vna-sd`, and `vna-drivers` re-exports the driver as `vna_drivers::sd` (T09b, `4188e4d`). `vna-fatfs` builds the original FatFs once for each board, exports its six disk hooks and lends `SdDisk` the same bus, clock and card during filesystem operations. Interrupts can run during the call. When the call returns the instrument thread continues at its caller. The host E5 fixture supplies a sector-backed card at the SPI registers.

Both boards deliver 48 interleaved reference/measurement pairs per DMA half at 192 kHz. The retained C configuration sets audio DMA priority. On F072, TIM2 and USART1 use priority 2 and can preempt priority-3 audio. EXTI0_1, EXTI2_3, ADC1_COMP and USB share priority 3 with audio. On F303 ADC12 also has priority 2 and can preempt audio. An active equal-priority handler can delay audio entry. Time spent with interrupts masked also delays entry. The audio IRQ copies the inactive half into a word-aligned local block and checks the DMA completion and error flags. It calls the sink with that snapshot only after a successful copy. A sequence and an overrun flag carry discontinuities across the boundary. The consumer checks sequence continuity. The bring-up sink records the latest sample and discontinuity. The instrument DSP callback belongs to T04 and T06.

The board adapters enforce addresses, alignment and peripheral access. The flash interface lends bytes in the saved-data window for in-place checksum validation. An aligned address yields a word-aligned slice on hardware and in the simulator. Its shared borrow excludes erase/program until validation finishes. `vna-hal/src/board.rs` records LCD controllers, dimensions, flash slot/config layout, maximum points and enabled options from `nanovna.h`, `hardware.h` and the two FatFs configurations.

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

The instrument runs on the ChibiOS main thread's process stack (PSP). Handlers use the exception stack (MSP). The bring-up loop checks both stack guards, services the console and sleeps for 100 TIM2 ticks. A paused pass therefore returns after 1 ms even if I²S stops or a USB or input edge arrives just before sleep. The host uses the same portable idle function with its virtual clock. The board reads TIM2 as a wrapping 32-bit count. The simulator accumulates sub-tick wire time at the selected board prescaler. No epoch or interrupt lock is needed to timestamp an input edge.

Console service is permitted at instrument-loop boundaries, in a DSP wait and in a modal wait that has released conflicting resources. The 4 ms PLL reset delay, LCD initialization and SD initialization hold their driver or bus. Flash erase and programming hold the exclusive flash owner. All five run to completion before control returns to a service point. Blocking calls run with interrupts enabled on the instrument thread. Critical sections around shared state use the Cortex-M save-and-restore implementation. A completed accumulator of up to 32 bytes can be copied under that mask in an ISR or on the thread.

`Workspace` owns two contiguous, word-aligned 2 KiB halves. The display can borrow two cells, or the whole 4 KiB. A storage lease reserves the second half for `FATFS` and `FIL` and leaves the first for file I/O or modal drawing. The FatFs wrapper scopes the disk backend to each C call. Board code lends the statically backed workspace. DMA accesses caller slices only while the synchronous operation has them borrowed. The C cancellation path disables both channels and confirms they released the addresses.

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

Cargo builds ChibiOS from the archive in the verified C baseline and uses the C target's compiler options, vector table, board initialization, interrupt handlers, USB descriptors and FatFs configuration. `rust/backend/Makefile` replaces the application translation units. The two board packages share `rust/boards/retained.rs`. Commit `df98c14` contains the historical pure-Rust startup sources and their build configuration.

All cross-language functions use the target C ABI, little-endian ILP32, with soft-float on H and hard-float on H4. No Rust enum or trait object is passed to C except the explicitly represented one-byte FatFs result. The C compiler checks its size along with the sector size, sector address width, configuration size and retained-reader offsets. The `config` alias awaits the T05b C-layout records and T06 adaptation. A panic disables maskable interrupts and halts, including inside a callback. Application threads allocate no heap.

| Symbols or family | Owner, lifetime and execution |
|---|---|
| `main` → `vna_rust_main` | ChibiOS initializes once on the main thread. Rust takes the peripheral singleton and the aligned 4 KiB `spi_buffer`. The entry never returns. |
| `config` | Exported 116-byte, word-aligned Rust object. C reads mode at byte 20 and battery offset at 24. Bring-up seeds those two fields from C defaults. Installation of the complete persisted configuration belongs to application integration. |
| `i2s_lld_serve_rx_interrupt`, `vna_audio_copy` | C owns both 96-halfword DMA buffers and copies a completed half synchronously into an IRQ-local Rust block. It checks the DMA position and completion/error flags. The registered Rust callback borrows only that copy, runs in the audio IRQ and receives a discontinuity after a dropped half. Repeated wrap during prolonged IRQ starvation needs hardware measurement. |
| `handle_button_interrupt`, `handle_touch_interrupt`, `vna_touch_mask` | A four-entry queue captures input, edge and 10 µs tick. `pending` observes queued edges or overflow. `poll` reports overflow once, followed by retained edges. |
| `disk_initialize/status/read/write/ioctl`, `get_fattime` | T09a supplies each hook through `vna-fatfs`. A scoped file callback borrows the disk, which shares the board SPI, clock and RTC timestamp source. The retained board archive contains startup and peripheral objects. |
| `vna_ticks`, `vna_thread_sleep` | TIM2 supplies the 32-bit wrapping 100 kHz counter in thread and IRQ context. Thread sleep uses a finite ChibiOS interval and splits the all-ones value. |
| `vna_cdc_connected`, `vna_usb_{event,generation,reset}`, `vna_stream_{read,write}`, `vna_uart_{clock,baud,reset}` | The installed USB event callback increments generation on reset, suspend and configuration before calling the retained handler. The board uses concrete ChibiOS buffer queues for CDC and byte queues for USART. Available bytes move immediately, and each blocking wait gets the remaining overall timeout. |
| `vna_spi_{init,select,begin,transfer,wait,release}` | SPI1 uses DMA channels 2 and 3. Display cells transfer directly from main SRAM. For a transmit slice in F303 CPU-only CCM the CPU sends its prefix and DMA sends its final byte from SRAM, preserving the scoped callback. A fault stops both DMA channels before the caller regains its slice. |
| `vna_i2c_transfer` | The concrete board method `I2cPort::use_working_timing` calls `vna_i2c_working_timing` to apply `STM32_I2C_TIMINGR`. The pinned C instrument switches to this timing after codec and I²S initialization. Register operations implement NACK and timeout handling, repeated START, and 255-byte reloads. The caller lends its slices through the blocking return. |
| `vna_gpio_{mode,set,get}`, `vna_adc_sample`, `vna_watchdog`, `vna_dac` | Typed pins and touch channels select the retained registers. The separate battery read preserves the signed offset, cache and absent-battery result. The DAC writes the low twelve bits. |
| `rtc_get_tr_bin/dr_bin`, `rtc_set_time/get_cal`, `vna_rtc_{trim,output,set_output,backup,save}` | The RTC handle reads time before date, validates Gregorian dates through 2099, encodes BCD for writes, and checks trim and five backup-word limits. |
| `flash_erase_pages`, `vna_flash_program` | The same handle lends both saved-record and full-device dump slices. Erase and program need its exclusive borrow and validate the saved-data bounds. The raw halfword primitive omits the original helper's implicit erase so separately written chunks survive. Identical halfwords are skipped. A different value requires an erased 0xffff halfword. A failed program can leave an already-written prefix. |
| `vna_reset/dfu` | Diverging system operations. H retains the magic-word reboot and lever check in `board.c`. H4 stops DMA and peripherals, masks and clears pending interrupts, and points VTOR at the ROM vector table. Its assembly handoff selects privileged thread mode on MSP, loads the initial MSP from the first ROM vector, enables interrupts and branches to the ROM reset vector. Physical DFU behavior awaits board authorization. |

The board samples live time from interrupt context without taking a ChibiOS lock. The C entry points for ordinary ChibiOS operations check PRIMASK and, on F303, BASEPRI before they call the kernel. The reset fixture invokes one of these paths with the mask already set and checks that it halts before enabling interrupts.

The shared linker rules bound flash load data below the first saved slot, and limit all main SRAM sections including the unused heap span below the reserved DFU address. Stack areas are NOLOAD. Original ChibiOS startup paints them with 0x55555555. The instrument loop checks the bottom word of each stack. Neither core implements MSPLIM. The sentinel detects exhaustion on the next loop pass and cannot contain an overflow that has already corrupted memory. The idle thread's working area is counted separately within static RAM.

`rust/run negative` inserts a real oversized load section in both images. `rust/run boot` executes both reset vectors and C initialization into the first Rust pulse. It scripts register-ready bits and elapsed ChibiOS boot sleeps, then advances the retained TIM2 counter. It preserves and checks the reserved DFU words. Physical timing, IRQ entry and return, USB enumeration, RF behavior and DFU remain bench checks.

The linked F072 boundary, blocking-loop comparison, stack observations and full-port budgets are recorded in [E1 and E5 measurements](E1-size.md).
