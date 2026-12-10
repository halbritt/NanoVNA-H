# NanoVNA-H / H4 Embassy Port Completion Plan (`SPEC.md`)

**Status:** Planning specification grounded directly in `/home/halbritt/git/NanoVNA-H` (`HEAD = b4c28ab5` on `master`; `docs/rust-port/INDEX.md` last updated at `64fa214e`).
**Scope:** Complete the repository's Rust firmware port onto Embassy (`embassy-executor`, `embassy-stm32`, `embassy-time`, `embassy-sync`, `embassy-usb-driver`, `embassy-futures`, `stm32-metapac`), migrating off the partial ChibiOS-based retained-C port (`rust/backend/`, `rust/boards/retained.rs`, `ChibiOS.7z`) while preserving the portable `no_std` Rust instrument core (`vna-core`, `vna-drivers`, `vna-sd`, `vna-app`) and deterministic host/emulator verification infrastructure.

> **Landing Note (`master@fff07d25`):** This plan was authored and independently verified against `b4c28ab5` (published HTML: https://artifact.harm.org/yc5tn8/nanovna-embassy-port-plan.html). Between `b4c28ab5` and `fff07d25`, several ChibiOS-retained baseline items listed as open below have already landed on `master`:
> - `H4-DMA-recovery`, RF recovery, and UI admission (`250deb0f`, `e8544961`, `a0486d8c`)
> - `H4-stack-current` exact-ELF static stack gate (`0ec0f898`, `7db9d25d`, `84733529`)
> - H4 linked flash persistence, scan, exFAT/LFN, and touch watchdog checks (`rust/checks/{instrument_flash,instrument_rf,h4_exfat,h4_touch}.py`)
> - F303 (`H4`) wiring in `tests/host-sim` with RLE8 capture comparison (`15bee95a`, `cb87dfd9`, `be404a0a`)
> - Five-slot headless F072 Rust instrument (`rust/boards/nanovna-h/headless.rs`, `vna-core/src/headless.rs`) and framed binary v1 Python serial client (`tools/nanovna-serial/`, `48e16fab`..`fff07d25`)
>
> The core ChibiOS-to-Embassy migration itself (`M0`–`M8`, replacing ChibiOS and `rust/backend/` with `embassy-*` / `stm32-metapac`) remains completely unstarted; when executing `M0`–`M8`, preserve the newly landed `headless` F072 binary and `h4_{exfat,touch}` / `instrument_{flash,rf}` / `headless_*` checks alongside the gates listed below.

---

## 0. Non-Negotiable Constraints & Ground Rules

1. **Dual-Target Hardware Definitions (`vna-hal/src/board.rs`, `hardware.h`, `NANOVNA_STM32_F{072,303}/*.ld`)**:
   - **NanoVNA-H4 (`F303`)**: `STM32F303xC` (`thumbv7em-none-eabihf`, hard-float FPv4-SP), **145,408 B** app flash (`0x0800_0000..0x0802_3800`), **116,736 B** saved data (`0x0802_3800..0x0804_0000`, 7 x 16 KiB slots + 2 KiB `config` at `0x0803_F800`), **40,960 B** main SRAM (`0x2000_0000..0x2000_A000`, top 4 B `0x2000_9FFC` reserved for DFU magic), **8,192 B** CPU-only CCM RAM (`0x1000_0000..0x1000_2000`), `480x320` ST7796S LCD, `401` max sweep points, writable exFAT + static LFN (`FF_MAX_LFN=22`).
   - **NanoVNA-H (`F072`)**: `STM32F072xB` (`thumbv6m-none-eabi`, soft-float), **98,304 B** app flash (`0x0800_0000..0x0801_8000`), **32,768 B** saved data (`0x0801_8000..0x0802_0000`, 5 x 6 KiB slots + 2 KiB `config` at `0x0801_F800`), **16,384 B** main SRAM (`0x2000_0000..0x2000_4000`, top 16 B `0x2000_3FF0..0x2000_4000` reserved for DFU magic), `0 B` CCM RAM, `320x240` ILI9341/ST7789 LCD, `101` max sweep points, 8.3 FAT12/16/32 only.
2. **Saved Flash & DFU Protection (`rust/backend/invariants.ld`, `docs/rust-port/HARDWARE-HANDOFF.md`)**:
   - Linker assertions MUST prevent firmware `.text`/`.rodata`/`.data` LMA from crossing `0x0802_3800` (H4) or `0x0801_8000` (H), prevent RAM sections from overlapping DFU magic addresses, and enforce 4-byte alignment + main-SRAM placement (never CCM) for all DMA buffers (`audio_dma`, `spi_buffer`, SPI discard/fill/CCM-tail staging).
3. **USB & Wire Compatibility (`usbcfg.c`, `docs/rust-port/COMPAT.md`)**:
   - Preserve USB VID `0x0483`, PID `0x5740`, `bcdUSB 0x0110`, `bcdDevice 0x0200`, non-IAD CDC ACM (`bDeviceClass=0x02`, `bNumConfigurations=1`, `0xC0` self-powered, 500 mA, 67-byte configuration descriptor with 5-byte Call Management Functional Descriptor, bulk EP1 `0x01`/`0x81` and interrupt EP2 `0x82`), product strings `"NanoVNA-H"` / `"NanoVNA-H4"`, manufacturer `"nanovna.com"`, `"400"` fallback serial (`CH_KERNEL` `4.0.0`), and 12-char mixed-UID serial when `VNA_MODE_USB_UID` is active (implemented via a custom `embassy-usb-driver` CDC-ACM descriptor/control layer over `embassy_stm32::usb::Driver`, since stock `embassy-usb` cannot emit `0x0110`, the 67-byte config, or EP1/EP2 order).
   - Preserve console framing (`\r\nNanoVNA Shell\r\n`, `ch> `, `err: busy\r\n`, 63-byte interactive / 127-byte `.cmd` line framing, `100 ms` `CONSOLE_WRITE_TIMEOUT` USB stall discard contract, unbounded blocking USART1).
4. **C Baseline & Oracle Isolation (`rust/checks/c-source-guard`, `rust/checks/c-baseline.pin`)**:
   - Reference oracles and `tests/` MUST continue reading pinned C sources (`cb6427c9c20002ebe26efd55808e50daee837bce` and `4837afc9748ef1850fb997988d2f70001d916ee9`) via `rust/checks/c-baseline` and `tests/reference-c-h4-4837afc/pin-source.sh`, never working-tree C files (`c-source-guard` enforced).
5. **Physical Hardware Gate (`docs/rust-port/HARDWARE-HANDOFF.md`, `INDEX.md`)**:
   - Physical hardware flashing/measurement remains **BLOCKED** until physical H4 hardware arrives (`hw-h4-absent`) and explicit owner flash authorization (`hw-rust-write-auth`) is granted. All host, Unicorn emulation, and host-sim checks MUST be runnable offline without physical hardware.
6. **Zero Heap Allocation & Deterministic Testability (`rust/Cargo.toml`, `DECISION.md`)**:
   - All firmware crates remain `#![no_std]` with zero dynamic heap allocation (`alloc` absent). `vna-core`, `vna-drivers`, `vna-sd`, `vna-app`, and `vna-sim` remain testable on `x86_64` host and under Unicorn `tests/target-emu`.

---

## 1. Repository & C Firmware Inventory

### 1.1 C Firmware Sources, Build System, & RTOS Tree
- **Build & Linker**:
  - `Makefile`: selects `TARGET=F072` (`PROJECT=H`, `cortex-m0`, soft-float) or `TARGET=F303` (`PROJECT=H4`, `cortex-m4`, `-mfpu=fpv4-sp-d16 -mfloat-abi=hard`), `-O2 -ffast-math -fsingle-precision-constant`, `-Os` on `COLD_OBJS` (`ui.o data_storage.o lcd.o hardware.o chprintf.o ff.o ffunicode.o`), `-DVNA_AUTO_SELECT_RTC_SOURCE`, `-lm`, `POST_MAKE_ALL_RULE_HOOK` checking 4-byte alignment of `spi_buffer`.
  - `NANOVNA_STM32_F072/STM32F072xB.ld` (`flash0`: 96k @ `0x08000000`, `flash7`: 32k @ `0x08018000`, `ram0`: 16k @ `0x20000000`) and `NANOVNA_STM32_F303/STM32F303xC.ld` (`flash0`: 142k @ `0x08000000`, `flash7`: 114k @ `0x0801C800` [unused 28 KiB gap before `0x08023800`], `ram0`: 40k @ `0x20000000`, `ram4`: 8k CCM @ `0x10000000`).
  - **RTOS Tree**: `ChibiOS.7z` (SHA-256 `11eb00d1...`, unpacked listing SHA-256 `40f382da...` per `rust/checks/c-baseline.pin`) is the **actual ChibiOS tree used by builds**. The `ChibiOS/` submodule directory in the repo is a different tree and is **not** used by `c-baseline` or the Rust build.
  - `chconf.h`: tickless 32-bit `systime_t` at `CH_CFG_ST_FREQUENCY = 100000` (10 µs/tick), `CH_CFG_ST_TIMEDELTA = 2`, `CORTEX_ENABLE_WFI_IDLE` off.
  - `halconf.h` & `mcuconf.h` (root + `NANOVNA_STM32_F072/mcuconf.h`, `NANOVNA_STM32_F303/mcuconf.h`): enables ChibiOS `SERIAL` (USART1), `USB`, `SERIAL_USB`; explicitly disables ChibiOS `PAL`, `ADC`, `DAC`, `EXT`, `GPT`, `I2C`, `I2S`, `SPI`, `RTC` so `hardware.c` provides custom register-level drivers.
- **Root C/Header Files & Modules**:
  - `main.c` (3,973 L): thread setup (`main` shell + `Thread1` sweep/UI, or single-thread with `VNA_SHELL_THREAD` disabled), console parser/dispatcher (47 linked commands, 13 disabled debug commands), sweep state machine, calibration (`eterm_calc_*`), FFT/time-domain transform, USB/USART init, RTC backup restore.
  - `ui.c` (4,215 L): menus, keypad, touch calibration/test, lever/button debounce/repeat, Touchstone S1P/S2P save/load, BMP/TIFF save/load, CAL SD save/load, `.cmd` / `config.ini` script runner, H4 DAC brightness menu.
  - `vna_modules/vna_browser.c` (362 L): SD file browser, paging, delete, screenshot viewer (`browser_open_file`).
  - `plot.c` (1,841 L): trace formats (S11/S21/Smith/SWR/delay), markers, grid, cell rendering, VBAT icon.
  - `measure.c` (833 L): LC match, cable, resonance, shunt/series LC, crystal, filter measurement overlays.
  - `lcd.c` (1,691 L): SPI1+DMA driver, ILI9341/ST7789/ST7796S panel init, cell transfer, AND SD card SPI protocol (`sd_*` / `disk_*`).
  - `si5351.c`/`si5351.h` (682/93 L), `tlv320aic3204.c` (401 L), `dsp.c`/`dsp.h` (251/129 L), `vna_math.c`/`vna_math.h` (747/86 L), `data_storage.c` (156 L), `common.c` (242 L), `chprintf.c` (667 L), `usbcfg.c`/`usbcfg.h` (368/26 L), `hardware.c`/`hardware.h` (125/334 L), `i2c_v2.c` (90 L), `spi.h` (80 L), `nanovna.h` (1,528 L).
  - Icons & Fonts: `icons_marker.c` (1,143 L), `icons_menu.c` (242 L), `numfont16x22.c` (693 L), `numfont20x22.c` (577 L), `numfont20x24.c` (697 L), `fonts/{Font5x7,Font6x10,Font7x11b,Font11x14,numfont16x22}.c`.
  - `FatFs/`: `ff.c` (7,071 L), `ffunicode.c` (15,593 L), `ff.h`, `ffconf_072.h` (8.3 FAT12/16/32), `ffconf_303.h` (exFAT + static LFN `FF_MAX_LFN=22`), `diskio.c`/`diskio.h`, `ffsystem.c`, `integer.h`.
  - Board HAL Drivers (`NANOVNA_STM32_F072/` vs `NANOVNA_STM32_F303/`): `board.{c,h,mk}`, `adc_v1.c` (F072) / `adc_v3.c` (F303), `dac_v1.c`, `dma_v1.c`, `exti_v1.c`, `flash.c`, `gpio_v2.c`, `i2s.c`, `rtc_v2.c`.

### 1.2 C Subsystems & Exact Hardware Resource Map

| Subsystem | F072 (NanoVNA-H) Implementation | F303 (NanoVNA-H4) Implementation |
|---|---|---|
| **Boot / DFU / Reset** | `board.c`: checks `0x20003FF0 == 0xDEADBEEF` or `PA2` (`GPIOA_PUSH`) held at `__early_init`; sets MSP `0x20002250`, jumps to ROM `0x1FFFC800+4`. | `board.c`: `__early_init` runs clock init only; `boardDFUEnter()` sets MSP from `*(0x1FFFD800)` and jumps to `*(0x1FFFD800+4)` directly. |
| **Clocks / Timers** | HSI/2 x 12 = 48 MHz PLL (`AHB/APB /1`), USB from HSI48, `I2C1SW=SYSCLK` (48 MHz). `TIM2` = 32-bit 100 kHz ChibiOS `ST`, `TIM3` = 1 kHz `TRGO` for touch ADC. | 8 MHz HSE x 9 = 72 MHz PLL (`AHB/APB2 /1`, `APB1 /2`), USB PLL/1.5 = 48 MHz, `I2C1SW=SYSCLK` (72 MHz). `TIM2` = 32-bit 100 kHz `ST`, `TIM3` = 1 kHz `TRGO`. |
| **I2S2 Audio + DMA** | `SPI2`/`I2S2` slave RX (`PB12` WS, `PB13` CK, `PB15` SD), PCM short-sync bit (`PCMSYNC`) in `I2SCFGR` (`0x0DB0` effective: `I2SMOD\|I2SE\|I2SCFG_0\|PCMSYNC\|PCM`), `DMA1_Channel4` circular 192 halfwords (2 x 48 `[i16;2]` @ 192 kHz), `DMA1_Channel4_5_6_7_IRQn` prio 3. | Same `SPI2`/`I2S2` (`I2SCFGR = 0x0DB0`) + `DMA1_Channel4` circular config; dedicated `DMA1_Channel4_IRQn` prio 3. Uses `__smlal*` into `int64_t` accumulators (`dsp.c`) vs F072 `float` accumulators (`main.c`). |
| **SPI1 + DMA (LCD & SD)** | `SPI1` (`PB3` SCK, `PB4` MISO, `PB5` MOSI), `PB6` LCD_CS, `PB7` LCD_CD, `PA15` LCD_RST, `PB11` SD_CS, `DMA1_Channel2` (RX) / `DMA1_Channel3` (TX), `spi_buffer` 4 KiB (`lcd.c`). ILI9341/ST7789 320x240. | Same `SPI1` pins + `DMA1_Channel2/3` (`APB2` 72 MHz), `480x320` ST7796S. Main SRAM only for DMA (CCM `0x10000000` is CPU-only). |
| **I2C1 (Si5351 & Codec)** | `I2C1` (`PB8` SCL, `PB9` SDA, AF1), `i2c_v2.c` (`0x50330309` init -> `0x00AA171E` 900 kHz). Si5351 (`0x60`), TLV320AIC3204 (`0x18`). | `I2C1` (`PB8`/`PB9`, AF4), `i2c_v2.c` (`0x01545064` init -> `0x00AA2841` 900 kHz); `4837afc` adds 20 ms unified deadline, spurious `BERR` clear, `PE=0` 3-read reset. |
| **USB CDC** | `usb_v3` internal DP pull-up (`PA11/PA12`, AF0), `USBD1` LP IRQ prio 3, `usbcfg.c` (`0483:5740`, non-IAD CDC ACM, EP1 bulk 64B, EP2 int 8B/16B). | `usb_v1` external `USB_DP_R_VDD` pull-up (`PA12` output low to disconnect, AF14 to connect), `USBD1` LP IRQ prio 3, `usbcfg.c` (`NanoVNA-H4`). |
| **USART1** | `PA9` TX / `PA10` RX, ChibiOS `SD1` (`hal_serial`), IRQ prio 2, 64-byte queues, no flow control. | Same `PA9`/`PA10`, `SD1`, IRQ prio 2, 64-byte queues, no flow control. |
| **ADC (Touch + VBAT)** | `adc_v1.c` `ADC1` (IRQ prio 3 shared `ADC1_COMP`): touch X=`CH6` (`PA6`), Y=`CH7` (`PA7`), `PB0/PB1` (`XN/YN`), `TIM3_TRGO` AWD watchdog, VBAT=`CH18` + VREFINT=`CH17` (5 s cache, stops/restarts AWD). | `adc_v3.c` `ADC1` (VBAT `CH17/CH18`) + `ADC2` (Touch `CH3`/`CH4` + `TIM3_TRGO` `EXT4` AWD1), `ADC1_2_IRQn` prio 2 (preempts audio!). |
| **DAC Backlight** | `dac_v1.c` present, `UI-BRIGHT` disabled (`__LCD_BRIGHTNESS__` off). | `dac_v1.c` `DAC1_CH2` (`PA5`) drives LCD backlight brightness (`__LCD_BRIGHTNESS__`). |
| **EXTI (Lever/Push)** | `exti_v1.c` `PA1` (LEVER1), `PA2` (PUSH), `PA3` (LEVER2) rising edge, IRQ prio 3 (`EXTI0_1`, `EXTI2_3`). | Same `PA1/PA2/PA3`, `exti_v1.c` explicitly overrides `mcuconf.h` and sets EXTI IRQ prio `6` (`NANOVNA_STM32_F303/exti_v1.c:42-48`). |
| **RTC + Backup** | `rtc_v2.c` LSE (`32768 Hz`) auto-select with LSI fallback, 5x 32-bit `RTC->BKP0R..4R`, 512 Hz `COE`, ppm trim. | Same `rtc_v2.c` LSE/LSI auto-select, 5x `BKP0R..4R`, 512 Hz `COE`, ppm trim. |
| **Internal Flash** | `flash.c`: 2 KiB pages, `0x0801_8000..0x0802_0000` (5 x 6 KiB slots + 2 KiB config), halfword program + readback. | `flash.c`: 2 KiB pages, `0x0802_3800..0x0804_0000` (7 x 16 KiB slots + 2 KiB config), halfword program + readback. |

### 1.3 Repository Verification, Oracle, & Simulation Harnesses

- **`tests/host/run.sh`**: Compiles and runs 13 F072-stub C11 host test suites (`test_fft.c`, `test_i2c_v2.c`, `test_wi1_tick_wrap.c` .. `test_wi10_housekeeping.c`, `test_wi12_shell_ui_concurrency.c`) with UBSan (`-fsanitize=undefined -fno-sanitize-recover=all`).
- **`tests/reference-c/run.sh`**: Builds pinned `cb6427c` C host library (`host/oracle_core.c`) and ARM ELFs (`arm/armexec.py` under Unicorn 2.1.4); generates and verifies 30 deterministic fixture files (`rust/fixtures/`, 7,751 rows) + 197 controls via `py/verify.py`.
- **`tests/reference-c-h4-4837afc/run.sh`**: Source-pinned offline H4 (`4837afc`, `NANOVNA_F303`) C11+UBSan oracle (`i2c_v2_oracle.c`, `rf_dma_recovery_oracle.c`) checking 20 I2C v2 cases (`h4-4837afc-i2c-v2.json`), 9 RF/DMA recovery scenarios (`h4-4837afc-rf-dma-recovery.json`), 2 positive + 19 negative controls.
- **`tests/reference-app/run.sh`**: Whole-application F072 C host oracle (`cb6427c`) running `nanovna-scenario 1` scripts (`S1`..`S4`) against `tests/sim-models/` (`lcd_ili9341`, `i2c_bus`, `tone_dut`, `flash`, `cdc_pipe`, `si5351_decode`) inside `systemd-run --user --scope` (`MemoryMax=6G`, `MemorySwapMax=0`).
- **`tests/sim-models/check.sh`**: ASan+UBSan unit tests (`test_*.c`) for all shared device models under `tests/sim-models/`.
- **`tests/host-sim/run`**: Runs production `no_std` Rust `vna-app` over `vna-sim` against `tests/sim-models/`, comparing against `tests/reference-app/` via `py/compare.py` + `py/check_mutants.py`. Currently wires **F072 only** (F303 host-sim unwired).
- **`tests/target-emu/run`**: Compiles production `vna-core` functions via `tests/target-emu/shim` for both `thumbv6m-none-eabi` (F072) and `thumbv7em-none-eabihf` (F303) under Unicorn 2.1.4 against `rust/fixtures/` (9 subjects, 16 target runs, 4,434 rows, ABI/canary/FPSCR/stack/callee checks, `--linked-elf` mode).
- **`tests/sd-read/build-oracle.sh`**: Builds later-C (`7f646b9`, `4837afc`) SD read oracle (`oracle.c`) for `F072` and `F303`.
- **`rust/checks/`**: `c-baseline` (extracts & verifies `cb6427c` + `ChibiOS.7z` via `unpack7z`), `c-source-guard` (prevents working-tree C leaks), `matrix` (verifies `docs/rust-port/MATRIX.md` against `HEAD` tests and `// matrix:` tags), `size-report` (ELF/LLD-map flash/SRAM attribution), `storage-boundary` (`rust/run negative`), `boot.py`, `transport.py`, `boundary.py`, `stack.py`, `instrument-images` + `instrument_stack.py` (16 linked Unicorn scenarios), `h4_i2c.py` (20-case strict I2C ELF check), `arithmetic.py`.

---

## 2. Existing Partial ChibiOS-Based Rust Port Inventory & Completion Status

### 2.1 Workspace Layout (`rust/`)
- `rust/Cargo.toml`: edition 2024, `opt-level = "z"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`. Members: `crates/*`, `boards/nanovna-h`, `boards/nanovna-h4`.
- `rust/rust-toolchain.toml`: pinned Rust `1.99.1` (`thumbv6m-none-eabi`, `thumbv7em-none-eabihf`).
- `rust/.cargo/config.toml`: sets `linker = "backend/retained-lld"` and `-C linker-flavor=ld.lld` for both ARM targets.
- `rust/run`: canonical runner (`test`, `build-h`, `build-h4`, `size`, `size-probes`, `e1`, `e1-h4`, `plain`, `stack`, `boundary`, `transport`, `negative`, `boot`, `instrument`, `matrix`, `check`).
- `rust/tools/gen-fonts.py` + `rust/tools/gen-fonts/`: generates `vna-core::gfx::generated` font/icon tables.
- `docs/rust-port/`: `INDEX.md`, `DECISION.md` (rev 5: single thread, blocking calls, retained C board support), `ARCHITECTURE.md`, `INVENTORY.md`, `BASELINE.md`, `COMPAT.md`, `E1-size.md`, `MATRIX.md`, `VERIFICATION.md`, `HARDWARE-HANDOFF.md`.

### 2.2 Portable `no_std` Rust Crates vs C/ChibiOS Retained Crates

| Crate | `#![no_std]` / Safety | Implemented Modules & Status | C / ChibiOS Coupling |
|---|---|---|---|
| `vna-hal` | `no_std`, `#![forbid(unsafe_code)]` | `lib.rs` (traits: `I2c`, `SpiBus`, `SpiTransaction`, `GpioPin`, `AudioBlockSink`, `Flash`, `ProgramFlash`, `Cdc`, `Adc`, `AdcWatchdog`, `Dac`, `InputEdges`, `SystemControl`, `Rtc`, `RtcControl`, `Monotonic`, `Uart`, `Ticks` @ 10 µs), `board.rs` (`H`, `H4` `Capabilities`), `workspace.rs` (`HWorkspace` 4 KiB 2x2 KiB aligned). | **Zero C coupling.** |
| `vna-core` | `no_std`, `#![deny(unsafe_code)]` | `app/` (`AppState`, settings, stimulus, defaults), `cal/`, `dsp/` (`F072Accumulator`, `F303Accumulator`, `SinCosTable`), `math/` (`fft`, `elementary`, `sqrt`, `trig`, `window`, `cconv`, `sin_table`), `sweep/` (`Acquisition`, `process`, `domain`), `storage/` (`Config`, `HStorage`/`H4Storage`, `raw`), `fmt/`, `console/` (`dispatch`, `handlers`, `input`, `wire`, `file`, `backend`), `gfx/` (`cell`, `color`, `font`, `generated`, `primitives`, `text`), `plot/`, `measure/`, `ui/` (`browser`, `callbacks`, `draw`, `input`, `keypad`, `menu`, `menu_data`, `normal`, `screens`), `files/` (`browser`, `calibration`, `fatfs`, `image`, `packbits`, `script`, `shell`, `touchstone`), `spi_clock.rs`, `idle()`. | Depends on `vna-fatfs` for FAT/exFAT filesystem ops; **zero ChibiOS coupling**. |
| `vna-sd` | `no_std`, `#![forbid(unsafe_code)]` | `sd/` (`crc`, `mod`, `traits`, `wire`): full SD SPI init, CMD0/CMD8/ACMD41/CMD12/CMD17/CMD18/CMD24/CMD25, single/multi-sector I/O over `vna-hal::SpiBus`. | **Zero C coupling.** |
| `vna-drivers` | `no_std`, `#![forbid(unsafe_code)]` | `lcd/` (`HPanel` ILI9341/ST7789, `H4Panel` ST7796S, `adapter`), `si5351/` (AN619 synth + band tables), `tlv320aic3204/` (codec init/mux), re-exports `vna_sd::sd`. | **Zero C coupling.** |
| `vna-app` | `no_std` | `lib.rs` (`Profile`, `Hal`, `Audio`, `load_config`, `boot`, `step`), `commands.rs`, `display.rs`, `browser.rs`, `files.rs`, `measurement.rs`, `sweep_port.rs`, `user_interface.rs`, `version_spec.rs`. | Depends on `vna-fatfs`; **zero ChibiOS coupling**. |
| `vna-sim` | `std`, `#![forbid(unsafe_code)]` | `VirtualClock`, `TimedSpi`, `SimSystem`, `InterruptSource` for deterministic host simulation. | **Zero C coupling.** |
| `vna-fatfs` | `no_std`, `#![deny(unsafe_op_in_unsafe_fn)]` | `build.rs` compiles `FatFs/ff.c` (and `ffunicode.c` for F303) from `c-baseline` with GCC `8.2.1` into `libfatfs.a`; `hook.rs` exports `disk_*` + `get_fattime` routing to `vna_sd::SdCard`; `fs.rs` scopes `FATFS`/`FIL`/`DIR` in `Workspace` upper 2 KiB. | **C FatFs dependency** (cleanly abstracted via `DiskBackend`/`SdDisk`). |

### 2.3 Retained C / ChibiOS Board Layer (`rust/backend/`, `rust/boards/`)
- `rust/backend/Makefile` & `rust/boards/build.rs`: builds ChibiOS (`startup`, `os/rt`, `os/hal` USB+Serial+Streams, `board.c`, `hardware.c`, `usbcfg.c`, `board_glue.c`, `spi_bus.c`) into `libretained.a`, patches `STM32F072xB.ld`/`STM32F303xC.ld` (NOLOAD stacks, DFU RAM end, F303 `0x08023800`), appends `invariants.ld`, and links `libgcc.a` + `libc_nano.a` via `retained-lld` (stripping `libcompiler_builtins` unless `VNA_ARITHMETIC=builtins`).
- `rust/boards/retained.rs` + `rust/boards/retained/{peripherals,spi,plain,probe,stack_probe}.rs`: FFI adapters implementing `vna-hal` traits over `board_glue.c` (`vna_ticks`, `vna_thread_sleep`, `vna_wait_for_interrupt`, `vna_i2c_transfer`, `vna_stream_*`, `vna_uart_*`, `vna_flash_program`, `vna_rtc_*`, `vna_adc_*`, `vna_dac`, `vna_gpio_*`, `vna_reset`, `vna_dfu`, `i2s_lld_serve_rx_interrupt`, `handle_button_interrupt`, `handle_touch_interrupt`) and `spi_bus.c` (`vna_spi_*` + F303 CCM bounce).
- `rust/boards/nanovna-h/` (`Cargo.toml`, `audio.rs`, `instrument.rs`, `INTEGRATION.md`) and `rust/boards/nanovna-h4/Cargo.toml` (shares `retained.rs` and `nanovna-h/instrument.rs` via `cfg(board_h4)`).

### 2.4 Current Completion Status & Open Gaps on `master` (`b4c28ab5`)
- **NanoVNA-H4 (`F303`)**: Instrument ELF links cleanly (**124,252 B** flash at `64fa214e`, **21,156 B** free below `145,408 B`; **37,176 B** static SRAM, **836 B** free below DFU `0x2000_9FFC` with 2,304 B PSP + 640 B MSP; `8,192 B` CCM RAM unused). Strict I2C `h4_i2c.py` 20/20 + 16 Unicorn linked scenarios (`instrument_stack.py`, worst observed PSP 1,720 / 2,304 B) + 259 host tests pass (`MX4-d` `6ace87b`).
- **NanoVNA-H (`F072`)**: Standalone Rust instrument **DOES NOT FIT** (`125,248 B` vs `98,304 B` limit, **+26,944 B over** at `4356c30`; E1 fixed cost alone ~`28,118 B` vs `24,000 B` gate; A24 4-slot trial closed FAIL; serial-UI study measured `71,908 B` / `69,428 B` without shipping authorization). C firmware remains shipping on F072.
- **Landed vs Open Work Items on `master` (`b4c28ab5`)**:
  - **Already landed since `64fa214e`**: `H4-Touchstone-RI` (`20e6235e`), `H4-SD-read` (`4738669d`), `H4-board-matrix-correction` (`ca5cfb78`), and `H4-release-metadata` (`b4c28ab5`).
  - **Open**:
    1. `H4-DMA-recovery`: runtime RF/DMA recovery carry-forward from `4837afc`.
    2. `H4-stack-current`: `rust/checks/size/stack/h4.toml` is pinned to `805ddb2` and names stale callers (`STACK-16f6b90` bound to `16f6b90` only; current release ELF static stack gate open).
    3. Unwired F303 in `tests/host-sim`: `tests/host-sim` only runs `F072` (`b2a3d99a` audit).
    4. Physical hardware qualification (`T16`) is **BLOCKED** (`hw-h4-absent`, `hw-rust-write-auth`, `MATRIX.md` hardware cells `UNIMPLEMENTED`).
    5. **Embassy Transition Gap**: `rust/Cargo.lock` currently has zero `embassy-*` or `stm32-metapac` dependencies; all board startup, RTOS scheduling, USB CDC, USART1, TIM2, SPI1+DMA, I2C1, I2S2+DMA, ADC+AWD, DAC, RTC, EXTI, and Flash still live in ChibiOS + `rust/backend/*.c`.

---

## 3. Target Embassy Architecture & ChibiOS-to-Embassy Transition Analysis

### 3.1 Core Architectural Strategy: Multi-Priority Embassy Runtime + Portable Sync Core
- **Design Problem (`DECISION.md` §3.8–3.9)**: Converting `vna-core` / `vna-app` (`ui`, `menu`, `keypad`, `browser`, `console`, `sweep`) to `async fn` inflates flash by 1.4x–3.2x (e.g., `+5.3 KiB` display, `+9.9 KiB` console state machine, `2,936 B` RAM task future) and introduces future-cancellation DMA soundness risks (`RV-A` H3/H4). Conversely, keeping ChibiOS violates the user's requirement to complete the Rust port on Embassy.
- **Selected Embassy Architecture**:
  1. **Keep `vna-core`, `vna-drivers`, `vna-sd`, `vna-app`, and `vna-sim` synchronous and portable** above `vna-hal` (preserving all 259+ host tests, `vna-sim`, `tests/host-sim`, and `tests/target-emu` determinism).
  2. **Replace ChibiOS, `rust/backend/*.c`, `hardware.c`, `usbcfg.c`, and `NANOVNA_STM32_F{072,303}/*` with pure-Rust Embassy board crates** (`embassy-executor` `0.10.0`, `embassy-stm32` `0.6.0`, `embassy-time` `0.5.2`, `embassy-time-driver` `0.2.3`, `embassy-sync` `0.8.0`, `embassy-usb-driver` `0.2.2`, `embassy-futures` `0.1.2`, `stm32-metapac` `21.0.0`, `cortex-m-rt`).
  3. **Two-Level Execution Model (Embassy `InterruptExecutor` + Single-`MSP` Bottom-of-RAM Instrument Loop)**:
     - **Preempting Embassy `InterruptExecutor` on Dedicated `TIM7` IRQ** (never `TIM6_DAC`, avoiding `DAC1_CH2` underrun collision): Runs async Embassy I/O tasks (custom CDC-ACM over `embassy_stm32::usb::Driver` + static 64 B / 128 B lock-free rings, and USART1 RX/TX pump), waking via our custom 32-bit `TIM2` `embassy-time-driver` and USB/USART interrupts without ChibiOS.
     - **NVIC Priority Hierarchy**:
       - **F303 (16 levels, 0..=15)**: `TIM2` (`2`), `USART1` (`2`), `ADC1_2` (`2`), `DMA1_Channel4` audio (`3`), `USB_LP` (`3`), `InterruptExecutor` `TIM7` (`4`), `EXTI0..3` (`6`).
       - **F072 (ARMv6-M, only 4 levels `0..=3`)**: `TIM2` (`0`), `USART1` (`1`), `DMA1_Channel4_5_6_7` audio (`2`), `USB` / `ADC1_COMP` / `EXTI` / `InterruptExecutor` `TIM7` (`3`). Shifting `audio` from `3` to `2` guarantees `InterruptExecutor` (`3`) can never preempt or starve 250 µs audio DMA blocks (`E2`).
     - **Thread-Mode Instrument Flow & Single-`MSP` Bottom-of-RAM Stack**: Executes `load_config()`, `vna_app::boot()`, and `vna_app::step()` in Thread mode (`#[cortex_m_rt::entry]`). Instead of `cortex-m-rt`'s default top-of-RAM stack (which silently corrupts `.bss` on overflow), the linker script places a **single combined `NOLOAD` `.stack` section at `0x2000_0000`** (`2,944 B` on H4 = `2,304 + 640`, `2,432 B` on H = `1,792 + 640`, with vector 0 = `__stack_end__` so `cortex-m-rt` initializes `MSP` to `__stack_end__` at reset, and `#[cortex_m_rt::pre_init]` painting `0x5555_5555` across `__stack_base__..SP` below the active stack pointer—or via naked assembly—checked every loop pass via `__stack_base__`), plus `invariants.ld` region symbols (`flash0`/`flash7`/`ram0`, `__ram0_free__`, `__ram0_end__`, `__stack_base__`/`__stack_end__`). `wait_for_interrupt()` arms a 1 ms `TIM2` CCR compare wake inside PRIMASK + `__WFI()`. Because USB and USART1 run in the preempting `InterruptExecutor` / ISRs, CDC and 64 B UART RX continue seamlessly during `4 ms` PLL delays, `200 ms` codec startup, and FatFs SD I/O.
     - **Audio DMA (`DMA1_Channel4` IRQ)**: Runs directly at interrupt level (`prio 2` F072 / `prio 3` F303), copying the completed half-buffer (`audio_dma[half]`) and invoking `AudioBlockSink` -> `Acquisition::block()` lock-free.

### 3.2 Subsystem-by-Subsystem ChibiOS-to-Embassy Transition Map

| Subsystem | ChibiOS / C Implementation | Embassy Replacement (`embassy-*` / `stm32-metapac`) | Key Transition Invariants & Edge Cases |
|---|---|---|---|
| **Startup, Vectors, Linker** | `ChibiOS` `crt0_v6m`/`v7m`, `vectors.c`, `NANOVNA_STM32_*/STM32*.ld` + `build.rs` patching | `cortex-m-rt` + custom `link.x` layout (`flash0`/`flash7`/`ram0`/`ram4`) + `invariants.ld` + `embassy_stm32::init(config)` | Preserve flash ceiling (`0x08023800` H4, `0x08018000` H), DFU RAM exclusion (`0x20009FFC` H4, `0x20003FF0` H), single `NOLOAD` `.stack` at `0x2000_0000` (`0x55555555` paint in `pre_init`, `size-report` symbols `__ram0_free__`/`__ram0_end__`/`__stack_base__`/`__stack_end__`), and `.ccmram (NOLOAD)` (`0x10000000`, 8 KiB on F303) zeroed before `vna_app::boot` for `GRAPH` (`~8,060 B`). |
| **Clocks & PLL** | `mcuconf.h` (`stm32_clock_init`): F303 8 MHz HSE x9=72 MHz, USB/1.5=48 MHz, APB1/2=36/72 MHz, I2C1=SYSCLK; F072 HSI/2 x12=48 MHz, HSI48 | `embassy_stm32::Config::rcc` (`Hse` 8 MHz + `Pll` x9 on F303; `Hsi` + `Pll` x12 + `Hsi48` on F072) + explicit `RCC.cfgr3().modify(\|w\| w.set_i2c1sw(...))` | **Verified crate behavior**: `embassy-stm32` `f013.rs` sets `FLASH->ACR` `WS2` at 72 MHz but leaves `PRFTBE` unset when `ahb_pre == DIV1` (`board.c:84` sets `PRFTBE`); explicitly set `FLASH.acr().modify(\|w\| w.set_prftbe(true))` after RCC init, and set `RCC.cfgr3` `I2C1SW=SYSCLK` (72 MHz H4 / 48 MHz H) so `I2C1` does not default to 8 MHz HSI. |
| **DFU Entry & Reset** | F072 `board.c` `__early_init` (`0x20003FF0` + `PA2` push check); F303 `board_glue.c::vna_dfu` VTOR/MSP ROM jump | F072: `#[cortex_m_rt::pre_init]` checks `0x20003FF0 == 0xDEADBEEF` or `PA2` high before `.data`/`.bss` init, jumps to `0x1FFFC800`; F303: disable USB/DMA/SPI/I2C/ADC/TIM/NVIC, set `VTOR=0x1FFFD800`, `MSP`, `cpsie i`, `bx` | F072 `pre_init` MUST run before `cortex-m-rt` zeroes `.bss` / initializes `.data`, paint `__stack_base__..SP` with `0x55555555` (vector 0 already sets `MSP = __stack_end__`), and must NOT clobber `0x20003FF0` unless jumping. F303 `vna_dfu` must clear `TIM2`, `TIM7` (`InterruptExecutor`), and NVIC bits cleanly before ROM jump. |
| **Time, Sleep, & `WFI`** | ChibiOS `TIM2` 100 kHz tickless `ST` (`vna_ticks`, `vna_thread_sleep`, `vna_wait_for_interrupt` 1 ms `virtual_timer_t`) | **Custom native 32-bit `TIM2` `embassy-time-driver`** (`embassy-time-driver` `0.2.3`, `tick-hz-100_000`) owning `TIM2` (`ARR=0xFFFF_FFFF` free-running 100 kHz), `CCR1` (async executor alarms), and `CCR2` (1 ms `WFI` wake) | **Verified crate conflict**: stock `embassy-stm32` `time-driver-tim2` (`gp16.rs`) forces `TIM2->ARR=0xFFFF` (16-bit) and claims all `TIM2` flags/IRQ, breaking `TIM2->CNT` 32-bit reads and Unicorn `TIMER+0x24` hooks. A custom 32-bit `TIM2` `Driver` keeps `BoardClock::now() == TIM2->CNT` lock-free from any ISR, keeps Unicorn `TIMER+0x24` hooks intact, and arms `CCR2 = now + 100` inside PRIMASK before `__WFI()`. |
| **USB CDC ACM** | `usbcfg.c` + ChibiOS `hal_usb`/`hal_serial_usb` (`SDU1`, `0483:5740`, non-IAD, UID serial, `usb_generation`) | **Custom `embassy-usb-driver` (`0.2.2`) CDC-ACM** over `embassy_stm32::usb::Driver` + `TIM7` `InterruptExecutor` pump task + 64 B RX / 128 B TX rings | **Verified `embassy-usb` incompatibility**: stock `embassy-usb` `0.6.0`/`0.7.0` rejects `bcdUSB 0x0110`, omits the 5 B Call Management Functional Descriptor (62 B vs 67 B), and swaps `0x81`/`0x82`. A thin custom CDC-ACM descriptor/control/endpoint handler over `embassy_stm32::usb::Driver` emits byte-exact `usbcfg.c` descriptors (incl. `"400"` fallback & 12-char UID serial), preserves `Cdc::reset(enabled)` queue flush without dropping enumeration, and handles F303 `usb_v1` `PA12` 100 ms low disconnect vs F072 `usb_v3` `BCDR.DPPU`. |
| **USART1 Console** | ChibiOS `hal_serial` (`SD1`, `PA9/PA10`, prio 2, 64 B queues, runtime `set_baud`) | `embassy_stm32::usart::BufferedUart` (or PAC IRQ-driven `USART1` ring) with 64 B RX/TX static buffers; reconfigures `BRR` on `Uart::set_baud` | `Uart::set_baud` must preserve `16..=65535` divisor validation, flush RX/TX rings on `reset()`, and support `transmit_serial` blocking until all bytes are queued (`CONSOLE_WRITE_TIMEOUT` applies only to USB). |
| **I2S2 Audio + DMA** | `NANOVNA_STM32_*/i2s.c` + `board_glue.c` (`SPI2` slave RX, `PB12/PB13/PB15`, `PCMSYNC`, circular `DMA1_Channel4` 96x2 halfwords, `vna_audio_copy`) | **Custom `stm32-metapac` / PAC driver** (`#\[interrupt\] DMA1_CHANNEL4` on F303, `DMA1_CHANNEL4_5_6_7` on F072) | **Verified crate gap**: `embassy-stm32` `0.6.0` omits `pub mod i2s` for `stm32f303cc`, and `stm32-metapac` `21.0.0` maps `stm32f303cc` `SPI2` to `spi_v3.rs` (missing `I2SCFGR`/`I2SPR` at `+0x1C`/`+0x20`). Use raw register writes to `SPI2` (`+0x1C` = `0x0DB0`, `+0x20` = `0`) + `DMA1_CH4` circular mode, keeping `vna_audio_copy` race checks (`HTIF`/`TCIF`/`CNDTR`). |
| **SPI1 + DMA (LCD & SD)** | `rust/backend/spi_bus.c` (`PB3/4/5`, `DMA1_CH2/3`, 4 KiB `spi_buffer`, `SourceLoan` drop-wait, F303 CCM bounce/tail) | Rust `Spi1Dma` adapter over `embassy_stm32::spi` or `stm32-metapac::SPI1` + `DMA1` CH2/CH3 (`embassy_stm32::dma`) | Must preserve `SourceLoan` synchronous join (`!CNDTR && !BSY && !RXNE`), bounded 20 ms+ transfer timeout, `fill()` 16-bit halfword DMA, error latch & SPI1 RCC reset on fault, and F303 `in_ccm(0x1000_0000..0x1000_2000)` CPU prefix + SRAM tail (`vna_spi_ccm_tail`). Do NOT clear `DMA1_CH4` (audio) flags! |
| **I2C1 (Si5351 & Codec)** | `board_glue.c::vna_i2c_transfer` + `i2c_v2.c` (`PB8/9`, 255 B `RELOAD`, `STM32_I2C_INIT_T` -> `STM32_I2C_TIMINGR`, `4837afc` 20 ms budget + `PE=0` 3-read reset) | Custom Rust `I2c1Port` over `stm32-metapac::I2C1` (with `embassy_stm32` pin/RCC setup) | `embassy_stm32::i2c::I2c` does not expose dynamic `TIMINGR` switch (`use_working_timing`) or exact `4837afc` `ES0204` spurious `BERR` clear + partial-`RXNE` prefix preservation + 3-read `PE=0` reset. Implementing `I2c1Port` directly on `pac::I2C1` guarantees 20/20 `h4_i2c.py` parity! |
| **ADC (Touch + VBAT) & TIM3** | `adc_v1.c` (F072) / `adc_v3.c` (F303) + `TIM3` 1 kHz `TRGO` + AWD1 IRQ | `stm32-metapac` / `embassy_stm32::adc` + `TIM3` 1 kHz `TRGO` + `ADC1_2` / `ADC1_COMP` IRQ handler | `embassy_stm32` `0.6.0` lacks `watchdog_v1` support on `adc/f3.rs` (`ADC2` AWD1 + `TIM3_TRGO` `EXT4`), and VBAT needs exact 5 s `VBAT_MEASURE_INTERVAL` cache, `VREFINT_CAL` (`0x1FFFF7BA`), `<100 -> None`, and F072 AWD pause/restart. Use `pac::ADC1`/`ADC2` + `pac::TIM3` for exact parity. |
| **DAC, GPIO, EXTI, RTC, Flash** | `dac_v1.c`, `gpio_v2.c`, `exti_v1.c`, `rtc_v2.c`, `flash.c` + `vna_flash_program` | `embassy_stm32::dac::DacChannel`, `gpio::Flex`/`Output`, `ExtiInput`/PAC `EXTI` (`PA1/2/3` rising edge), `pac::RTC` (LSE auto-select + LSI fallback + 5 `BKPxR`), `embassy_stm32::flash` / `pac::FLASH` halfword verify | `flash::program` must skip implicit erase and enforce erased (`0xFFFF`) check + identical skip (`!= 0` on F072) + readback verify. `RTC` must read `TR` before `DR` inside critical section and support raw BCD + `BKP0R..4R` + 512 Hz `COE`. |
| **Storage / FatFs & C Runtime** | `vna-fatfs` compiling C `FatFs/ff.c` + `ffunicode.c` (`libfatfs.a`), routing `disk_*` to `vna-sd::SdCard`; `libc_nano.a`/`libgcc.a` | **Phase 1 (H4)**: Keep `vna-fatfs` (calling Rust `SdDisk` over Embassy `Spi1Dma`, zero ChibiOS/`libretained.a`) for writable **exFAT + LFN** parity (`FF_MAX_LFN=22`). Provide `strchr` (minimal `#[unsafe(no_mangle)]` C-ABI Rust symbol or `libc_nano.a`) + `mem*`; on F072 retain `libgcc.a` soft-float (or verify `E2 <= 150 µs` before switching to `compiler-builtins`). | `DECISION.md` §3.7 notes no mature `no_std` writable exFAT+LFN crate exists; `vna-fatfs` needs `strchr`/`mem*` (`DECISION.md:99`), and `E1-size.md:248-250` shows `libgcc.a` gives better F072 E2 margin (`136.4 µs` / `32 B` stack vs `144.6 µs` / `56–100 B`). |

### 3.3 Target-Specific Constraints & NanoVNA-H4 (`F303`) vs NanoVNA-H (`F072`) Phasing
- **NanoVNA-H4 (`F303`) — Primary Embassy Shipping Target**:
  - Current ChibiOS-based Rust H4 ELF uses `124,252 B` flash (**21,156 B free** below `145,408 B`). Dropping ChibiOS kernel + HAL + USB (`~7.6 KiB`) and adding `embassy-executor` + `embassy-stm32` + custom `embassy-usb-driver` CDC-ACM + custom 32-bit `TIM2` driver (`~8–12 KiB` estimated) comfortably fits inside `145,408 B` flash.
  - **Main SRAM Relief via CCM RAM (`8,192 B` @ `0x1000_0000`)**: Today H4 has only **836 B** free in main SRAM (`37,176 B` static + `2,304 B` PSP + `640 B` MSP = `40,120 B` of `40,956 B` below DFU) because `GRAPH` (`vna_core::plot::Plot`, `~8,060 B` total: `8,020 B` `index` + `20 B` `DirtyMap` + scalars) sits in main `.bss`. Placing `GRAPH` alone in `.ccmram (NOLOAD)` (leaving `~132 B` free in CCM, so `MEASUREMENTS`/`Console`/`Ui` stay in main SRAM) and zeroing `.ccmram` explicitly in `pre_init` before `vna_app::boot` frees **~8,060 B of main SRAM** without consuming flash LMA, while keeping all DMA buffers (`audio_dma`, `spi_buffer`, SPI bounce tail) strictly in main SRAM (`ram0`) as enforced by `invariants.ld`.
- **NanoVNA-H (`F072`) — Phased Decision Gate**:
  - **Recorded Hard Fact (`INDEX.md`, `E1-size.md`)**: Even with ChibiOS (`22.5 KiB` retained C), the full standalone Rust H instrument links at **125,248 B** (`+26,944 B` over the `98,304 B` 5-slot flash limit), and `E1` fixed cost alone is `28,118 B` vs the `24,000 B` gate. Replacing ChibiOS/C USB (`1.4 KiB + 3.9 KiB`) with Embassy will not eliminate a `+26.9 KiB` deficit for the full standalone UI+Plot+SD+Measure image on F072.
  - **Phasing Plan for F072**:
    1. Build the Embassy board layer (`boards/embassy/` or feature-unified `boards/nanovna-h` + `boards/nanovna-h4`) so **both** `thumbv7em-none-eabihf` (F303) and `thumbv6m-none-eabi` (F072) compile cleanly, pass `M1..M5` peripheral/subsystem bring-up tests inside `98,304 B` flash (using a dedicated analysis link only if an M5 SD bring-up image temporarily overflows), and run full-instrument Unicorn (`instrument-images` via `checks/h-analysis-link`).
    2. At the final **M8 F072 Gate**, measure exact Embassy F072 image sizes (`size-report`) and present owner-gated options: (a) keep C firmware shipping on F072 standalone while shipping Embassy Rust on H4; or (b) authorize a reduced-feature/serial-UI Embassy F072 build (analogous to the `71,908 B` / `69,428 B` serial-UI study) or external-flash/reduced-slot layout if desired.

### 3.4 Transitional & ChibiOS Decommissioning Strategy
1. **Parallel Bring-Up Before Retirement**: Introduce Embassy dependencies (`embassy-*`, `stm32-metapac`, `cortex-m-rt`) in `rust/Cargo.toml` and build the new Embassy board crate(s) (`rust/boards/embassy/` or updated `nanovna-h4`/`nanovna-h` behind a feature/crate boundary) alongside `retained.rs` during M1–M6 so `rust/run check` stays green at every commit.
2. **Oracle & Simulator Continuity**: `vna-core`, `vna-drivers`, `vna-sd`, `vna-app`, `vna-sim`, `tests/host-sim`, `tests/target-emu`, and `tests/reference-c*` remain untouched in their core contracts; `tests/host-sim` is extended to wire `F303` (`H4`) alongside `F072`.
3. **Clean Retirement (M7)**: Once H4 Embassy passes all size, static stack, Unicorn (`boot`, `transport`, `boundary`, `h4_i2c`, `instrument`), and host-sim gates:
   - Switch `boards/nanovna-h4` (and `boards/nanovna-h` Embassy target) to the Embassy entrypoint by default.
   - Remove `rust/backend/` (`board_glue.c`, `spi_bus.c`, `Makefile`), `rust/boards/retained.rs`, `rust/boards/retained/*`, and `arm-none-eabi-gcc` ChibiOS compilation from `rust/boards/build.rs`. Explicitly retain either `libgcc.a`/`libc_nano.a` linking (or a thin `rust-lld` wrapper / `build.rs` link-arg + `strchr` shim in `vna-fatfs` if switching away from `libc_nano.a`, keeping `libgcc.a` for F072 E2 soft-float margin).
   - Keep `rust/checks/c-baseline` + `ChibiOS.7z` **only** for offline reference oracles (`tests/reference-app`, `tests/reference-c`), never linked into the Rust firmware binary.

---

## 4. Ordered Milestones: Scope, Deliverables, & Objective Verification

### M0 — Baseline Stabilization, Embassy Dependencies, & Workspace Setup
- **Scope**:
  - Pin and lock the Embassy dependency graph in `rust/Cargo.toml` / `rust/Cargo.lock` (`embassy-executor` `0.10.0`, `embassy-stm32` `0.6.0`, `embassy-time` `0.5.2`, `embassy-time-driver` `0.2.3`, `embassy-sync` `0.8.0`, `embassy-usb-driver` `0.2.2`, `embassy-futures` `0.1.2`, `stm32-metapac` `21.0.0`, `cortex-m-rt`) using cached/offline-compatible versions matching `rust-toolchain.toml` (`1.99.1`).
  - Resolve remaining open `master` (`b4c28ab5`) H4 items: `H4-DMA-recovery` against `tests/reference-c-h4-4837afc/` and `H4-stack-current` (`rust/checks/size/stack/h4.toml`) on the current ELF (`H4-Touchstone-RI` `20e6235e`, `H4-SD-read` `4738669d`, `H4-board-matrix-correction` `ca5cfb78`, and `H4-release-metadata` `b4c28ab5` are already landed).
  - Create Embassy board crate skeleton (e.g., `rust/boards/embassy/` shared module or feature-gated `embassy` module in `nanovna-h4`/`nanovna-h`) without breaking existing `rust/run check`.
- **Deliverables / Files Touched**:
  - `rust/Cargo.toml`, `rust/Cargo.lock`, `rust/boards/embassy/` (or `rust/boards/nanovna-h4/src/`), `rust/.cargo/config.toml` (add `rust-lld` profile for Embassy binaries alongside transitional `retained-lld`).
- **Exit Criteria & Objective Verification**:
  - `rust/run check` passes (all 259+ host tests, `size-probes`, `sizes`, `instrument-images`).
  - `tests/reference-c-h4-4837afc/run.sh check` and `tests/host-sim/run check` pass.
  - Minimal Embassy `#[cortex_m_rt::entry]` + `TIM7` `InterruptExecutor` noop binary compiles and links cleanly for `thumbv7em-none-eabihf` (`stm32f303cc`) and `thumbv6m-none-eabi` (`stm32f072cb`) via `cargo build --locked --release`.

### M1 — Startup (`cortex-m-rt`), Linker Layout, Clocks/RTC, 32-bit `TIM2` Driver, Flash, & DFU
- **Scope**:
  - Replace ChibiOS `crt0`/vectors/`board.c` + `NANOVNA_STM32_*/*.ld` patching with custom `link.x` (`F303`: `flash0` `145,408 B` @ `0x0800_0000`, `flash7` @ `0x0802_3800`, `ram0` `0x2000_0000` len `0x9FFC`, `ram4` 8 KiB @ `0x1000_0000`; `F072`: `flash0` 96 KiB @ `0x0800_0000`, `flash7` @ `0x0801_8000`, `ram0` `0x2000_0000` len `0x3FF0`) + updated `invariants.ld`. Place single `NOLOAD` `.stack` at bottom of `ram0` (`0x2000_0000`: `2,944 B` on H4, `2,432 B` on H) with vector 0 = `__stack_end__`, paint `0x5555_5555` across `__stack_base__..SP` (below current `SP`, or via naked assembly) and zero `.ccmram (NOLOAD)` in `#[cortex_m_rt::pre_init]`, and emit `__ram0_free__`/`__ram0_end__`/`__stack_base__`/`__stack_end__` symbols.
  - Configure `embassy_stm32::Config::rcc` (F303: 8 MHz HSE x 9 = 72 MHz, APB1/2 = 36/72 MHz, USB /1.5 = 48 MHz; F072: HSI/2 x 12 = 48 MHz, HSI48 USB), explicitly enable `FLASH.acr().modify(|w| w.set_prftbe(true))` on F303 (since `f013.rs` omits `PRFTBE` when `ahb_pre == DIV1`), and set `RCC.cfgr3().modify(|w| w.set_i2c1sw(...))` for `I2C1=SYSCLK`.
  - Implement custom native 32-bit `TIM2` `embassy-time-driver` (`0.2.3`, `tick-hz-100_000`, `ARR=0xFFFF_FFFF` free-running, `CCR1` async alarms, `CCR2` 1 ms `WFI` wake), `BoardClock` (`Monotonic::now()` lock-free 32-bit `TIM2->CNT` read, `delay()`), bounded 1 ms `wait_for_interrupt()` (`TIM2->CCR2 = now + 100` inside PRIMASK + `__WFI()`), `FlashPort` (`Flash` + `ProgramFlash`), `RtcPort`, and `System` (F072 `#[pre_init]` DFU `0x2000_3FF0`/`PA2` jump, F303 clean teardown + `VTOR`/`MSP` jump to `0x1FFF_D800`).
- **Deliverables / Files Touched**:
  - `rust/boards/embassy/{link_f303.x,link_f072.x,invariants.ld,clock.rs,flash.rs,rtc.rs,system.rs,mod.rs}`, `rust/boards/nanovna-h4/`, `rust/boards/nanovna-h/`.
- **Exit Criteria & Objective Verification**:
  - Negative linker tests (`rust/checks/storage-boundary` adapted for Embassy) reject oversized `.data`/flash load past `0x0802_3800` (H4) / `0x0801_8000` (H) and reject DMA symbols placed in `.ccmram`.
  - Unicorn boot/clock/flash/DFU check (extended `rust/checks/boot.py`): both Embassy ELFs (`<= 98,304 B` on F072) execute `Reset_Handler` -> `pre_init` -> clock/PRFTBE/CFGR3 init -> 32-bit `TIM2` (`TIMER+0x24`) tick advance -> 1 ms `wait_for_interrupt` `CCR2` wakeup; F072 DFU magic and F303 `enter_dfu()` jump cleanly; flash erase + halfword program + readback pass.

### M2 — Custom CDC-ACM (`embassy-usb-driver`) & USART1 Transport (`Cdc`, `Uart`, `DisplayOutput`)
- **Scope**:
  - Implement custom CDC-ACM device/descriptor/endpoint handler over `embassy-usb-driver` (`0.2.2`) + `embassy_stm32::usb::Driver` on a dedicated `TIM7` `InterruptExecutor` (F303 `TIM7` prio `4`, `USB_LP` prio `3`; F072 `TIM7`/`USB` prio `3` below `audio` prio `2`): emit byte-exact `usbcfg.c` descriptors (VID `0x0483`, PID `0x5740`, `bcdUSB 0x0110`, `bcdDevice 0x0200`, non-IAD `bDeviceClass=0x02`, `0xC0` self-powered 500 mA, 67-byte config descriptor incl. 5 B Call Management Functional Descriptor, bulk EP1 `0x01`/`0x81`, interrupt EP2 `0x82` `bInterval=255`, `"400"` fallback & 12-char mixed-UID serial when `VNA_MODE_USB_UID` set).
  - Handle F303 `usb_v1` external `PA12` 1.5k pull-up disconnect (drive `PA12` push-pull low 100 ms before `Driver::new`) vs F072 `usb_v3` `BCDR.DPPU`.
  - Update atomic `usb_generation` on suspend/reset/configured; bridge CDC OUT/IN to lock-free 64 B RX / 128 B TX rings implementing `vna_hal::Cdc` (including `Cdc::reset(enabled)` ring-flush/enable without dropping USB enumeration) and `DisplayOutput`.
  - Implement `USART1` (`PA9`/`PA10`, IRQ prio `2` on F303 / `1` on F072, 64 B RX/TX rings, runtime `BRR` `set_baud` with `16..=65535` check) implementing `vna_hal::Uart` and `Serial::transmit_serial`.
- **Deliverables / Files Touched**:
  - `rust/boards/embassy/{usb.rs,usart.rs}`.
- **Exit Criteria & Objective Verification**:
  - Descriptor byte-audit unit test verifies emitted device & 67-byte config descriptors match `usbcfg.c` byte-for-byte (incl. `bcdUSB 0x0110`, EP1/EP2 addresses, `"400"` fallback, and UID serial).
  - Adapted Unicorn `rust/checks/transport.py` runs on both Embassy ELFs (`<= 98,304 B` on F072): verifies CDC connect/echo, `Cdc::reset(enabled)` queue flush, `100 ms` stall timeout + stall probe + generation-bump recovery, USART1 partial timeout, and baud validation.

### M3 — I2S2+DMA Audio Subsystem & I2C1/v2 (`4837afc` Recovery) + RF Drivers
- **Scope**:
  - Implement `I2s2Audio` driver using `stm32-metapac` / direct register access for `SPI2`/`I2S2` (`PB12` WS, `PB13` CK, `PB15` SD; `I2SCFGR` at `+0x1C` = `0x0DB0` [`I2SMOD | I2SE | I2SCFG_0 | PCMSYNC | PCM`], `I2SPR` at `+0x20` = `0`) and `DMA1_Channel4` circular mode (`audio_dma: [[u32; 48]; 2]` in main SRAM, `HTIE | TCIE`, `DMA1_CHANNEL4` IRQ prio `3` on F303 / `DMA1_CHANNEL4_5_6_7` prio `2` on F072). Preserve `vna_audio_copy` race detection (`HTIF`/`TCIF`/`CNDTR`/`TEIF`) and `AudioBlockSink` -> `Acquisition::block()` lock-free handoff.
  - Implement `I2c1Port` (`PB8`/`PB9`, AF4 on F303 / AF1 on F072) directly on `pac::I2C1` implementing `vna_hal::I2c` + `use_working_timing()`: 255-byte `RELOAD`, repeated `START`, dynamic `TIMINGR` switch (`STM32_I2C_INIT_T` -> `STM32_I2C_TIMINGR`), and exact `4837afc` H4 recovery (single 20 ms / 2,000-tick deadline, in-place spurious `BERR` clear, `NACKF`/`ARLO`/`OVR` precedence, partial `RXNE` prefix preservation, `PE=0` + 3 APB `CR1` reads on error).
- **Deliverables / Files Touched**:
  - `rust/boards/embassy/{audio.rs,i2c.rs}`.
- **Exit Criteria & Objective Verification**:
  - `rust/checks/h4_i2c.py` + `tests/reference-c-h4-4837afc/py/verify.py` (`h4-4837afc-i2c-v2.json`) passes **20/20** strict cases + 14 `PE=0` recovery retries + 256/257 `RELOAD` wrap test on the Embassy H4 ELF.
  - Unicorn `audio` IRQ test (extended `boundary.py` / `arithmetic.py`) verifies half-buffer copy, `HTIF+TCIF` overrun detection (`discontinuity=true`), and `F303Accumulator` (`__smlal` / `int64_t`) / `F072Accumulator` cycle & stack budget (`<= 150 µs` on F072).

### M4 — Shared SPI1+DMA Bus, LCD Panel, Touch ADC+Watchdog, DAC Backlight, & EXTI
- **Scope**:
  - Implement `Spi1Dma` (`PB3/4/5`, `PB6` LCD_CS, `PB7` LCD_CD, `PB11` SD_CS, `DMA1_CH2/3`, `spi_buffer` 4 KiB in main SRAM) implementing `vna_hal::SpiBus` & `SpiTransaction`: `SourceLoan` Drop-join (`!CNDTR && !BSY && !RXNE`), bounded timeout + `RCC` `SPI1` reset on fault, 16-bit halfword `fill()`, F303 `.ccmram` CPU-prefix + `vna_spi_ccm_tail` SRAM byte bounce, and never clearing `DMA1_CH4` (audio) flags.
  - Implement `Analog` (`Adc` + `AdcWatchdog`) + `TIM3` 1 kHz `TRGO`: F303 `ADC1` (`VBAT` CH17/18, 5 s cache) + `ADC2` (Touch CH3/4 + `EXT4` `AWD1` IRQ prio `2`); F072 `ADC1` (Touch CH6/7 + `VBAT` CH17/18 + `AWD` pause/restart, IRQ prio `3`); `Pin` (`GpioPin` for `PA6/7`, `PB0/1`, `PA15` LCD_RST), `DacPort` (`DAC1_CH2` `PA5` 12-bit backlight on H4), and `Inputs` (`EXTI1/2/3` rising-edge IRQ prio `6` on F303 / prio `3` on F072 -> 4-entry timestamped ring with overflow detection).
- **Deliverables / Files Touched**:
  - `rust/boards/embassy/{spi.rs,adc.rs,dac.rs,gpio.rs,exti.rs}`.
- **Exit Criteria & Objective Verification**:
  - Unicorn `rust/checks/boundary.py` passes on both Embassy ELFs (`<= 98,304 B` on F072): verifies `start_write` cell overlap + `Drop` join while `BSY`/RXNE pending, timeout fault latch + CS high + `0xFF` reads, F303 CCM transmit bounce, DAC 12-bit mask, ADC VBAT `<100 -> None` + offset, AWD mask on IRQ, and EXTI 4-entry ring overflow.

### M5 — SD Card + Storage Subsystem (`vna-sd` + `vna-fatfs` on Embassy SPI1)
- **Scope**:
  - Wire `vna-fatfs` (`disk_initialize/status/read/write/ioctl`, `get_fattime`) directly to Embassy `Spi1Dma` + `vna-sd::SdCard` + `RtcPort::fat_timestamp()`, preserving `HWorkspace::storage()` 2 KiB / 2 KiB split (`FATFS`/`FIL` in upper half `<= 1,952 B`, scratch in lower half) and `SdDisk` scoping without ChibiOS `board_glue.c`.
  - Provide the C runtime symbols required by `vna-fatfs` (`FatFs/ff.c` + `ffunicode.c` compiled with `arm-none-eabi-gcc` `8.2.1`) without `libretained.a`: supply `strchr` (minimal `#[unsafe(no_mangle)]` C-ABI Rust symbol in `vna-fatfs` or retained `libc_nano.a`) and `mem*`, and retain `libgcc.a` soft-float/division on F072 so `E2` audio margin stays `<= 150 µs` (`136.4 µs` vs `144.6 µs` with `compiler-builtins`). Keep `vna-fatfs` on H4 for writable **exFAT + LFN** parity; for F072 M5 bring-up, verify ELF fits `<= 98,304 B` (or use a dedicated analysis link if M5 FatFs+Embassy temporarily exceeds `98,304 B`).
- **Deliverables / Files Touched**:
  - `rust/boards/embassy/sd.rs` (or `mod.rs`), `rust/crates/vna-fatfs/` (minimal `strchr` / hook symbol independence from ChibiOS).
- **Exit Criteria & Objective Verification**:
  - `cargo test --locked -p vna-sd -p vna-fatfs` and `tests/sd-read/` oracle comparisons pass.
  - Unicorn SD stack/modal probe (`rust/checks/stack.py` adapted to Embassy H4/H ELFs): mounts modeled FAT12/FAT32/exFAT volume via `Spi1Dma`, creates/seeks/reads/verifies/unlinks file, and exercises ACMD41 10 ms retry sleep + nested audio/TIM2/USART1 IRQs cleanly within the combined `.stack` bounds.

### M6 — Full `vna-app` Integration on Embassy, F303 Host-Sim Wiring, & Size/Stack Gates
- **Scope**:
  - Wire `vna_app::{load_config, boot, step}` and `vna_app::Hal` onto the Embassy board runtime (`T13_APP`, `config` symbol alias at `AppState::CONFIG_OFFSET`, `GRAPH` `~8,060 B` placed alone in `.ccmram (NOLOAD)` on F303 and zeroed in `pre_init`, `MEASUREMENTS`, `spi_buffer` + `audio_dma` in main `.bss`).
  - Wire `F303` (`H4`) into `tests/host-sim` (`SimDisplaySpi` 480x320 ST7796S, 401-pt `H4` profile, 116,736 B `flash.bin`, `4837afc` RF/DMA recovery assertions) alongside `F072`, resolving audit `b2a3d99a`.
  - Update `rust/checks/instrument_stack.py` (replacing ChibiOS `USBD1`/`observed_usb`/`vna_stream_write` symbol hooks with Embassy USB/ring hooks) and `rust/checks/size/stack/h4.toml` (`H4-stack-current`) for single-`MSP` Embassy call-graph analysis, and enforce `invariants.ld` + `size-report` gates.
- **Deliverables / Files Touched**:
  - `rust/boards/embassy/instrument.rs`, `rust/boards/nanovna-h4/src/main.rs` (or updated `Cargo.toml`), `rust/checks/{instrument_stack.py,size-report,size/stack/h4.toml}`, `tests/host-sim/{src/*,scenarios/*,py/compare.py}`.
- **Exit Criteria & Objective Verification**:
  - **H4 Flash & RAM Gate**: Embassy H4 ELF links within `<= 145,408 B` flash (target `<= 135 KiB` leaving `>= 10 KiB` reserve), DMA buffers strictly in `0x2000_0000..0x2000_9FFC`, non-DMA `GRAPH` in `.ccmram (NOLOAD)` (`<= 8,192 B`), and main SRAM free below DFU `>= 2 KiB` after `.stack`.
  - **Static & Dynamic Stack Gate**: Static call-graph bound (`max(dynamic_max, static_callgraph) + max_nested_irq_frames`) fits inside H4 single `.stack` (`2,944 B`) with `>= 128 B` margin; `rust/checks/instrument-images` passes all **16** linked Unicorn scenarios (8 scenarios x H analysis link + H4 Embassy ELF).
  - **Host-Sim Gate**: `tests/host-sim/run --use-tree check` (or updated pin) and F072/F303 `compare-rust` pass (`S0_m1`, `S1`, `S2`, plus H4 RF/DMA/Touchstone/SD-read scenarios).

### M7 — ChibiOS & `rust/backend/` Decommissioning and Full Matrix Verification
- **Scope**:
  - Make the Embassy runtime the sole firmware implementation for `nanovna-h4` (and `nanovna-h` analysis/Embassy target).
  - Retire `rust/backend/` (`board_glue.c`, `spi_bus.c`, `Makefile`, `retained-lld`), `rust/boards/retained.rs`, `rust/boards/retained/*`, and ChibiOS compilation from `rust/boards/build.rs`. Keep `libgcc.a` (and `libc_nano.a` if not replaced by `vna-fatfs` `strchr`) linked via `build.rs` + `rust-lld` (stripping `libcompiler_builtins` on F072 via a thin `rust-lld` wrapper if `libgcc.a` soft-float is retained for E2). Update `size-report`, `stack.py`, and `bound.py` for single-`.stack` Embassy linker symbols (`__stack_base__`/`__stack_end__`, `__ram0_free__`/`__ram0_end__`). Note: `rust/checks/c-baseline` retains `ChibiOS.7z` unpacking **solely** for offline reference oracles (`tests/reference-app`, `tests/reference-c`).
  - Update `docs/rust-port/{ARCHITECTURE.md,DECISION.md,MATRIX.md,INDEX.md}` to reflect Embassy completion and run `rust/checks/matrix` + `rust/checks/c-source-guard`.
- **Deliverables / Files Touched**:
  - Remove `rust/backend/`, `rust/boards/retained.rs`, `rust/boards/retained/`; update `rust/boards/build.rs`, `rust/.cargo/config.toml`, `rust/run`, `rust/checks/*`, `docs/rust-port/*`.
- **Exit Criteria & Objective Verification**:
  - `rust/run check` passes end-to-end with zero ChibiOS/C board sources linked into `nanovna-h4` (`arm-none-eabi-nm` confirms zero `ch*`/`hal*`/`usbcfg*`/`board_glue*` symbols in ELF).
  - `rust/checks/c-source-guard` passes with 0 faults; `rust/checks/matrix` passes with all applicable host, build/emu, and simulation cells updated and verified.

### M8 — Whole-Target Emulation Parity, Bench Hardware Qualification, & F072 Decision Gate
- **Scope**:
  - Run `tests/target-emu/run --linked-elf <H4_ELF> --target F303` (with explicit C-ABI `emu_*` probes if gated) and `rust/checks/h4_i2c.py` + `tests/reference-c-h4-4837afc/py/verify.py` on the final decommissioned Embassy H4 ELF.
  - Execute physical bench qualification on NanoVNA-H4 (once `hw-h4-absent` and `hw-rust-write-auth` clear) following `docs/rust-port/HARDWARE-HANDOFF.md` procedures: DFU round-trip (`0483:df11` <-> `0483:5740`), USB CDC descriptor/enumeration + 100 ms stall resilience, I2S2 waveform (`PCMSYNC` short-vs-long sync capture on scope/logic analyzer), I2C1 `0x01545064` / `0x00AA2841` electrical waveform, SPI1 LCD/SD concurrent stress, 10-minute picture-viewer idle (`compat-viewer-wait`), OSLT sweep accuracy, and stack high-water mark check.
  - **NanoVNA-H (`F072`) Decision Gate**: Present measured Embassy F072 link sizes (`full` vs `serial-UI` / `no-SD` / `reduced-UI`) alongside shipping C firmware (`96,404 B` / `98,304 B`) for owner disposition (`keep C on F072` vs `authorize reduced-scope Embassy F072`).
- **Deliverables / Files Touched**:
  - `docs/rust-port/HARDWARE-HANDOFF.md` (H4 Embassy bench results), `docs/rust-port/MATRIX.md` (hardware cells populated after bench run), `docs/rust-port/INDEX.md`.
- **Exit Criteria & Objective Verification**:
  - All offline gates (`tests/reference-c/run.sh check`, `tests/reference-c-h4-4837afc/run.sh check`, `tests/host/run.sh`, `tests/sim-models/check.sh`, `tests/target-emu/run`, `tests/host-sim/run --use-tree check`, `rust/run check`) pass on the final H4 Embassy ELF.
  - Hardware qualification sign-off recorded in `MATRIX.md` (blocked offline until physical H4 hardware & `hw-rust-write-auth` are present).
  - Explicit F072 disposition recorded with measured Embassy ELF flash/SRAM numbers.
