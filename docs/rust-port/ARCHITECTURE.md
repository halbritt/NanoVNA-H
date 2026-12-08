# Firmware boundary and execution

`rust/run check` tests the host crates and links each board. The core, HAL traits and device drivers are allocation-free `no_std` crates. The host clock advances inside a blocking delay or a paused service pass. This document describes the first synchronous A10 implementation at `af7fd26`. R11 requires a further HAL amendment and measurements on its resulting link.

## Hardware boundary

`vna-hal/src/lib.rs` describes bus operations. A driver supplies an unshifted seven-bit I²C address. One SPI owner selects the display or SD card, selects a clock for that operation and returns a guard for the whole transaction. SD initialization can clock the bus with both selects high. A guard spans all command, response and data phases, including waits. GPIO configuration, ADC channel sampling, RTC calendar access, flash page erase, halfword programming and CDC partial reads/writes are independent contracts. A nonempty CDC write waits for capacity and returns the accepted prefix. The caller retains the rest.

`start_write` keeps the source slice borrowed while a render callback fills the other cell. The measured implementation releases the DMA source before returning. `finish` waits for RX and the last wire bit. R11 found that dropping the selection between those calls can truncate the final pixels. Its required amendment joins the wire inside the scoped call and on ordinary guard release.

`vna-fatfs` builds the original FatFs once for each board, exports its six disk hooks and lends `SdDisk` the same bus, clock and card during filesystem operations. Interrupts can run during the call. When the call returns the instrument thread continues at its caller. The host E5 fixture supplies a sector-backed card at the SPI registers.

Both boards deliver 48 interleaved reference/measurement pairs per DMA half at 192 kHz. The retained C configuration sets audio DMA priority. On F072, TIM2 and USART1 use priority 2 and can preempt priority-3 audio. ADC1_COMP and USB also use priority 3. On F303 ADC12 also has priority 2 and can preempt audio. An active equal-priority handler can delay audio entry. Time spent with interrupts masked also delays entry. The interrupt calls the sample sink while it holds that half. It performs the time-critical reduction before returning the buffer to DMA. A sequence and an overrun flag carry discontinuities across the boundary. The consumer checks sequence continuity. The bring-up sink records the latest sample and discontinuity. The instrument DSP callback belongs to T04 and T06.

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

The instrument runs on the ChibiOS main thread's process stack (PSP). Handlers use the exception stack (MSP). The bring-up loop checks both stack guards, services the console and sleeps for 100 TIM2 ticks. A paused pass therefore returns after 1 ms even if I²S stops or a USB or input edge arrives just before sleep. The host uses the same portable idle function with its virtual clock. A10 at `af7fd26` still extends TIM2 ticks to 64-bit microseconds. R11 calls for matching C's wrapping 32-bit ticks in the next pin.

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

Cargo builds ChibiOS from the shipped archive and uses the C target's compiler options, vector table, board initialization, interrupt handlers, USB descriptors and FatFs configuration. `rust/backend/Makefile` replaces the application translation units. The two board packages share `rust/boards/retained.rs`. Historical pure-Rust startup sources are under `rust/boards/prototype`. Commit `df98c14` retains their original build configuration.

All cross-language functions use the target C ABI, little-endian ILP32, with soft-float on H and hard-float on H4. No Rust enum or trait object is passed to C except the explicitly represented one-byte FatFs result. The C compiler checks its size along with the sector size, sector address width, configuration size and retained-reader offsets. The `config` alias awaits the T05b C-layout records and T06 adaptation. A panic disables maskable interrupts and halts, including inside a callback. Application threads allocate no heap.

| Symbols or family | Owner, lifetime and execution |
|---|---|
| `main` → `vna_rust_main` | ChibiOS initializes once on the main thread. Rust takes the peripheral singleton and the aligned 4 KiB `spi_buffer`. The entry never returns. |
| `config` | Exported 116-byte, word-aligned Rust object. C reads mode at byte 20 and battery offset at 24. Bring-up seeds those two fields from C defaults. Installation of the complete persisted configuration belongs to application integration. |
| `i2s_lld_serve_rx_interrupt`, `vna_audio_copy` | C owns both 96-halfword DMA buffers and copies a completed half synchronously into an IRQ-local Rust block. It checks the DMA position and completion/error flags. The registered Rust callback borrows only that copy, runs in the audio IRQ and receives a discontinuity after a dropped half. Repeated wrap during prolonged IRQ starvation needs hardware measurement. |
| `handle_button_interrupt`, `handle_touch_interrupt`, `vna_touch_mask` | Rising lever EXTI events and first-hit touch events enter a four-entry timestamped ring. Overflow is reported. The IRQ masks the ADC watchdog before enqueuing. The task explicitly rearms it. |
| `disk_initialize/status/read/write/ioctl`, `get_fattime` | T09a at `635b5fd` supplies every hook in `vna-fatfs`. Rust mounts the volume in the workspace and lends `SdDisk` the card, board SPI, clock and RTC timestamp callback. The retained board archive contains no FatFs objects. |
| `vna_ticks/thread_sleep/stack_guards` | The 100 kHz TIM2 counter supplies time including inside an ISR. Paused service uses a bounded ChibiOS thread sleep. Both stack sentinels are checked each pass. |
| `vna_cdc_connected/cdc_write_ready/stream_read/stream_write/uart_clock/uart_baud` | A10 reads immediately. It limits a write to one 64-byte packet and passes a 20-tick timeout. A partial CDC write latches a stall. Subsequent calls check queue capacity under the CPU mask before retrying. Reset or configure clears the output queue. R11 moves stall policy to the console and adds timed I/O and a USB event generation. |
| `vna_spi_{init,select,begin,transfer,wait,cancel,release}` | SPI1 and DMA channels 2 and 3 follow `lcd.c`. DMA transmits directly from a display cell. A static discard byte drains RX. F303 uses a CPU transfer when a caller's slice is in CCM. Transfer errors stop both DMA channels. |
| `vna_i2c_transfer` | C retains the bus timing setup. Register operations implement NACK and timeout handling, repeated START, and 255-byte reloads. The caller lends its slices through the blocking return. |
| `vna_gpio_{mode,set,get}`, `vna_adc_sample/watchdog/dac` | Typed pins exclude SPI chip selects. Numeric channels are checked by the Rust adapter. The separate vbat operation preserves the signed offset, five-second cache and absent-battery result. The retained ADC re-arms an active touch watchdog after sampling. The DAC checks the 12-bit limit. |
| `rtc_get_tr_bin/dr_bin`, `rtc_set_time/get_cal`, `vna_rtc_{trim,output,set_output,backup,save}` | The RTC handle reads time before date, validates Gregorian dates through 2099, encodes BCD for writes, and checks trim and five backup-word limits. |
| `flash_erase_pages`, `vna_flash_program` | The same handle lends both saved-record and full-device dump slices. Erase and program need its exclusive borrow and validate the saved-data bounds. The raw halfword primitive omits the original helper's implicit erase so separately written chunks survive. Identical halfwords are skipped. A different value requires an erased 0xffff halfword. A failed program can leave an already-written prefix. |
| `vna_reset/dfu` | Diverging system operations. H retains the magic-word reboot and lever check in `board.c`. H4 quiesces DMA, peripherals and interrupt sources before calling the original ROM jump. Physical DFU behavior awaits board authorization. |

The board samples live time from interrupt context without taking a ChibiOS lock. The C entry points for ordinary ChibiOS operations check PRIMASK and, on F303, BASEPRI before they call the kernel. The reset fixture invokes one of these paths with the mask already set and checks that it halts before enabling interrupts.

The shared linker rules bound flash load data below the first saved slot, and limit all main SRAM sections including the unused heap span below the reserved DFU address. Stack areas are NOLOAD. Original ChibiOS startup paints them with 0x55555555. The instrument loop checks the bottom word of each stack. Neither core implements MSPLIM. The sentinel detects exhaustion on the next loop pass and cannot contain an overflow that has already corrupted memory. The idle thread's working area is counted separately within static RAM.

`rust/run negative` inserts a real oversized load section in both images. `rust/run boot` executes both reset vectors and C initialization into the first Rust pulse. It scripts register-ready bits and elapsed ChibiOS boot sleeps, then advances the retained TIM2 counter. It preserves and checks the reserved DFU words. Physical timing, IRQ entry and return, USB enumeration, RF behavior and DFU remain bench checks.

The linked F072 boundary, blocking-loop comparison, stack observations and full-port budgets are recorded in [E1 and E5 measurements](E1-size.md).
