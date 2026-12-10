# NanoVNA-H / H4 Embassy Port Completion Plan (Rev 2)

**Status:** Revised planning specification grounded in `/home/halbritt/git/NanoVNA-H` (`master@de7df9c5` / builds reproduced at `9ee62288`) and updated to incorporate all build-backed findings from [FEASIBILITY.md](../../FEASIBILITY.md) (verdicts: **H4 proceed with revised gates**, **F072 full instrument STOP**, **F072 headless DEFER**).
**Scope:** Complete the NanoVNA-H4 (`STM32F303xC`) Rust firmware port onto Embassy (`embassy-executor`, `embassy-stm32`, `embassy-time`, `embassy-sync`, patched `embassy-usb`, `embassy-futures`, `stm32-metapac`, `cortex-m-rt`), removing ChibiOS and C board support (`rust/backend/`, `rust/boards/retained*`, `hardware.c`, `usbcfg.c`) while preserving the portable `no_std` Rust instrument core (`vna-core`, `vna-drivers`, `vna-sd`, `vna-app`) and deterministic host/emulator verification infrastructure. **Scope clarity:** this is a **ChibiOS and C board-code removal**, not a 100% C removal — `vna-fatfs` retains C FatFs (`FatFs/ff.c` + `ffunicode.c` via GCC `8.2.1`) for H4 writable exFAT + LFN (`FF_MAX_LFN=22`).

---

## 0. Non-Negotiable Constraints & Ground Rules

1. **Target Scope & Hardware Definitions (`vna-hal/src/board.rs`, `hardware.h`, `NANOVNA_STM32_F{072,303}/*.ld`, `FEASIBILITY.md` §1)**:
   - **NanoVNA-H4 (`F303`) — Primary Embassy Shipping Target**: `STM32F303xC` (`thumbv7em-none-eabihf`, hard-float FPv4-SP), **145,408 B** app flash (`0x0800_0000..0x0802_3800`), **116,736 B** saved data (`0x0802_3800..0x0804_0000`, 7 x 16 KiB slots + 2 KiB `config` at `0x0803_F800`), **40,960 B** main SRAM (`0x2000_0000..0x2000_A000`, top 4 B `0x2000_9FFC` reserved for DFU magic), **8,192 B** CPU-only CCM RAM (`0x1000_0000..0x1000_2000`), `480x320` ST7796S LCD, `401` max sweep points, writable exFAT + static LFN (`FF_MAX_LFN=22`).
   - **NanoVNA-H (`F072`) Full Standalone Instrument — STOPPED at M0**: `STM32F072xB` (`thumbv6m-none-eabi`, soft-float), **98,304 B** app flash (`0x0800_0000..0x0801_8000`, 5 x 6 KiB slots + 2 KiB `config`), **16,384 B** main SRAM (`0x2000_0000..0x2000_3FF0` usable below DFU magic). The full standalone Rust instrument overflows `98,304 B` by **+28,716 B** at `HEAD` (`FEASIBILITY.md` §1.2, §3.1), and the Embassy transport slice alone links at `17,912 B` (exceeding the `~15 KiB` gross removable F072 board layer). Production C firmware remains shipping on standalone NanoVNA-H.
   - **NanoVNA-H (`F072`) Headless (`--features headless`) — Separate Reduced Product (DEFERRED)**: Already landed on the retained backend at **27,160 B** flash / `12,472 B` static SRAM with the framed binary v1 Python client (`tools/nanovna-serial/`). Preserved untouched on the retained backend through `M0`–`M8`; migrating it to Embassy is deferred unless explicitly chosen as a bench proving vehicle (§5 Q3).
2. **Saved Flash & DFU Protection (`rust/backend/invariants.ld`, `docs/rust-port/HARDWARE-HANDOFF.md`)**:
   - Linker assertions MUST prevent firmware `.text`/`.rodata`/`.data` LMA from crossing `0x0802_3800` (H4), prevent RAM sections from overlapping DFU magic (`0x2000_9FFC`), enforce `.ccmram (NOLOAD)` contains **only** `GRAPH`, and enforce 4-byte alignment + main-SRAM placement (never CCM) for all DMA buffers (`audio_dma`, `spi_buffer`, SPI discard/fill/CCM-tail staging).
3. **USB & Wire Compatibility (`usbcfg.c`, `docs/rust-port/COMPAT.md`)**:
   - Preserve USB VID `0x0483`, PID `0x5740`, `bcdUSB 0x0110`, `bcdDevice 0x0200`, non-IAD CDC ACM (`bDeviceClass=0x02`, `bNumConfigurations=1`, `0xC0` self-powered, 500 mA, 67-byte configuration descriptor with 5-byte Call Management Functional Descriptor, bulk EP1 `0x01`/`0x81` and interrupt EP2 `0x82`), product string `"NanoVNA-H4"`, manufacturer `"nanovna.com"`, `"400"` fallback serial (`CH_KERNEL` `4.0.0`), and 12-char mixed-UID serial when `VNA_MODE_USB_UID` is active.
   - **Implementation change (Rev 2, `FEASIBILITY.md` F5):** Deliver byte-exact descriptors via a minimal `[patch.crates-io]` fork of **`embassy-usb 0.6.0`** (adding `UsbVersion::OneOne = 0x0110`, gating `GET_DESCRIPTOR(BOS)` to STALL for `< 0x0201`, inserting the 5-byte Call Management descriptor, and exposing explicit endpoint addresses in `CdcAcmClass`) — **do not** write a custom USB device/control-transfer stack over `embassy-usb-driver`.
   - Preserve console framing (`\r\nNanoVNA Shell\r\n`, `ch> `, `err: busy\r\n`, 63-byte interactive / 127-byte `.cmd` line framing, `100 ms` `CONSOLE_WRITE_TIMEOUT` USB stall discard contract, unbounded blocking USART1).
4. **C Baseline & Oracle Isolation (`rust/checks/c-source-guard`, `rust/checks/c-baseline.pin`)**:
   - Reference oracles and `tests/` MUST continue reading pinned C sources (`cb6427c9c20002ebe26efd55808e50daee837bce` and `4837afc9748ef1850fb997988d2f70001d916ee9`) via `rust/checks/c-baseline` and `tests/reference-c-h4-4837afc/pin-source.sh`, never working-tree C files (`c-source-guard` enforced).
5. **Physical Hardware Gate & Backend Retention (`docs/rust-port/HARDWARE-HANDOFF.md`, `FEASIBILITY.md` F2)**:
   - Physical hardware flashing/measurement remains **BLOCKED** until physical H4 hardware arrives (`hw-h4-absent`) and explicit owner flash authorization (`hw-rust-write-auth`) is granted.
   - Proceeding offline requires `DECISION.md` revision 6 explicitly superseding rev 5's hardware-first deferral (§5 Q1). The retained ChibiOS backend MUST remain buildable and green on every commit as the shipping fallback until **M8 hardware qualification passes**; backend deletion happens only in **M9**.
6. **Zero Heap Allocation & Deterministic Testability (`rust/Cargo.toml`, `DECISION.md`)**:
   - All firmware crates remain `#![no_std]` with zero dynamic heap allocation (`alloc` absent). `vna-core`, `vna-drivers`, `vna-sd`, `vna-app`, and `vna-sim` remain testable on `x86_64` host and under Unicorn `tests/target-emu`.

---

## 1. Repository & C Firmware Inventory

### 1.1 C Firmware Sources, Build System, & RTOS Tree
- **Build & Linker**:
  - `Makefile`: selects `TARGET=F072` (`PROJECT=H`, `cortex-m0`, soft-float) or `TARGET=F303` (`PROJECT=H4`, `cortex-m4`, `-mfpu=fpv4-sp-d16 -mfloat-abi=hard`), `-O2 -ffast-math -fsingle-precision-constant`, `-Os` on `COLD_OBJS` (`ui.o data_storage.o lcd.o hardware.o chprintf.o ff.o ffunicode.o`), `-DVNA_AUTO_SELECT_RTC_SOURCE`, `-lm`, `POST_MAKE_ALL_RULE_HOOK` checking 4-byte alignment of `spi_buffer`.
  - `NANOVNA_STM32_F072/STM32F072xB.ld` (`flash0`: 96k @ `0x08000000`, `flash7`: 32k @ `0x08018000`, `ram0`: 16k @ `0x20000000`) and `NANOVNA_STM32_F303/STM32F303xC.ld` (`flash0`: 142k @ `0x08000000`, legacy `flash7`: 114k @ `0x0801C800` patched by `rust/boards/build.rs:136` to `0x08023800` matching `hardware.h:208-213` — the 145,408 B app window already includes that range with no extra gap; `ram0`: 40k @ `0x20000000`, `ram4`: 8k CCM @ `0x10000000`).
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
- **`tests/host-sim/run`**: Runs production `no_std` Rust `vna-app` over `vna-sim` against `tests/sim-models/`, comparing F072 against `tests/reference-app/` (`py/compare.py`, `py/check_mutants.py`) and verifying F303 (`S0_h4`, `S0_h4_rle8`, `py/verify_f303.py`, `py/verify_f303_capture_c.py`).
- **`tests/target-emu/run`**: Compiles production `vna-core` functions via `tests/target-emu/shim` for both `thumbv6m-none-eabi` (F072) and `thumbv7em-none-eabihf` (F303) under Unicorn 2.1.4 against `rust/fixtures/` (9 subjects, 16 target runs, 4,434 rows, ABI/canary/FPSCR/stack/callee checks; `--linked-elf` mode is exploratory and not citable for `MATRIX.md`).
- **`tests/sd-read/build-oracle.sh`**: Builds later-C (`7f646b9`, `4837afc`) SD read oracle (`oracle.c`) for `F072` and `F303`.
- **`rust/checks/`**: `c-baseline` (extracts & verifies `cb6427c` + `ChibiOS.7z` via `unpack7z`), `c-source-guard` (prevents working-tree C leaks), `matrix` (verifies `docs/rust-port/MATRIX.md` against `HEAD` tests and `// matrix:` tags), `size-report` (ELF/LLD-map flash/SRAM attribution), `storage-boundary` (`rust/run negative`), `boot.py`, `transport.py`, `boundary.py`, `stack.py`, `instrument-images` + `instrument_stack.py` + `instrument_flash.py` + `instrument_rf.py` + `h4_exfat.py` + `h4_touch.py` (24 linked Unicorn scenarios), `headless_device.py` + `headless_interop.py`, `h4_i2c.py` (20-case strict I2C ELF check), `arithmetic.py`. Note: `rust/run check` (`rust/run:115`) runs `c-source-guard`, `matrix`, `host_test`, `size_probes`, `sizes`, and `instrument-images`, and **omits** `boot`, `transport`, `boundary`, `stack`, `negative`, `check-headless`, and `h4_i2c.py`.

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

### 2.4 Current Completion Status & Open Gaps on `master` (`9ee62288` / `de7df9c5`)
- **NanoVNA-H4 (`F303`)**: Instrument ELF links cleanly (**127,448 B** flash reproduced at `9ee62288`, **17,960 B** free below `145,408 B`; **37,176 B** static SRAM, **836 B** free below DFU `0x2000_9FFC` with `2,304 B` PSP + `640 B` MSP; `8,192 B` CCM RAM unused). Exact-ELF static stack profile (`rust/checks/size/stack/h4.toml`, 181 resolved sites: PSP `2,172/2,304 B`, MSP `464/640 B`), strict I2C `h4_i2c.py` 20/20, **24** Unicorn linked scenarios (`instrument_stack`, `instrument_flash`, `instrument_rf`, `h4_exfat`, `h4_touch`), F303 `tests/host-sim` (`S0_h4`, `S0_h4_rle8`), and host tests all pass.
- **NanoVNA-H (`F072`) Full Standalone Instrument**: **DOES NOT FIT** — overflows `98,304 B` by **+28,716 B** at `9ee62288` (implied `~127,016 B`); gross removable board layer is `~15 KiB`, while the Embassy transport slice alone links at `17,912 B`. C firmware (`96,404 B`) remains shipping on standalone F072.
- **NanoVNA-H (`F072`) Headless (`--features headless`)**: Separate reduced product landed at **27,160 B** flash / `12,472 B` static SRAM (`1,464 B` SRAM free) with framed binary v1 Python serial client (`tools/nanovna-serial/`) and checks (`headless_device.py`, `headless_interop.py`).
- **Remaining Open Gaps**:
  1. **Embassy Transition Gap**: `rust/Cargo.lock` still has zero `embassy-*` or `stm32-metapac` dependencies; all board startup, RTOS scheduling, USB CDC, USART1, TIM2, SPI1+DMA, I2C1, I2S2+DMA, ADC+AWD, DAC, RTC, EXTI, and Flash still live in ChibiOS + `rust/backend/*.c` (`20,819 B` total board layer on H4: `13,972 B` C/ChibiOS + `6,847 B` Rust glue).
  2. **Physical Hardware Qualification (`T16`)**: **BLOCKED** (`hw-h4-absent`, `hw-rust-write-auth`, `MATRIX.md` hardware cells `UNIMPLEMENTED`).
  3. **Governance**: `DECISION.md` rev 5 defers pure-Rust board crates until hardware + flash auth + instruments exist; proceeding offline requires `DECISION.md` rev 6 (§5 Q1).

---

## 3. Target Embassy Architecture & ChibiOS-to-Embassy Transition Analysis

### 3.1 Core Architectural Strategy: Multi-Priority Embassy Runtime + Portable Sync Core
- **Design Problem (`DECISION.md` §3.8–3.9)**: Converting `vna-core` / `vna-app` (`ui`, `menu`, `keypad`, `browser`, `console`, `sweep`) to `async fn` inflates flash by 1.4x–3.2x (e.g., `+5.3 KiB` display, `+9.9 KiB` console state machine, `2,936 B` RAM task future) and introduces future-cancellation DMA soundness risks (`RV-A` H3/H4). Conversely, keeping ChibiOS fails the goal of completing the H4 Rust port on Embassy.
- **Selected Embassy Architecture (NanoVNA-H4 / `STM32F303xC`)**:
  1. **Keep `vna-core`, `vna-drivers`, `vna-sd`, `vna-app`, and `vna-sim` synchronous and portable** above `vna-hal` (preserving all host tests, `vna-sim`, `tests/host-sim`, and `tests/target-emu` determinism). Forbid `block_on(async ...)` in foreground waits so future-cancellation hazards never re-enter.
  2. **Replace ChibiOS, `rust/backend/*.c`, `hardware.c`, `usbcfg.c`, and `NANOVNA_STM32_F303/*` with a pure-Rust Embassy board crate** (`embassy-executor 0.10.0`, `embassy-stm32 0.6.0` with `time-driver-tim4`, `embassy-time 0.5.2`, `embassy-sync 0.8.0`, patched `embassy-usb 0.6.0`, `embassy-futures 0.1.2`, `stm32-metapac 21.0.0`, `cortex-m-rt 0.7.7`).
  3. **Two-Level Execution Model (Embassy `InterruptExecutor` + Single-`MSP` Bottom-of-RAM Instrument Loop)**:
     - **Preempting Embassy `InterruptExecutor` on Dedicated `TIM7` IRQ** (never `TIM6_DAC`, avoiding `DAC1_CH2` underrun collision): Runs async Embassy I/O tasks (patched `embassy-usb` CDC-ACM over `embassy_stm32::usb::Driver` + static 64 B RX / 128 B TX rings, and USART1 RX/TX pump), waking via stock **`time-driver-tim4`** (using H4's completely free `TIM4`) and USB/USART interrupts. Bound each `TIM7` task poll to at most one packet before yielding/re-pending; `TIM7` tasks touch only their drivers and ring ends — never `AppState`, `Console`, or `Wire` (`RefCell`).
     - **Explicit NVIC Priority Hierarchy (`FEASIBILITY.md` F6 — MUST call `NVIC::set_priority` on every IRQ before enabling, because Embassy defaults to `P0`!)**:
       - **F303 (16 levels, 0..=15)**: `TIM2` (`2`), `TIM4` (`2`), `USART1` (`2`), `ADC1_2` (`2`), `DMA1_Channel4` audio (`3`), `USB_LP_CAN_RX0` (`3`, CAN clock kept off), `InterruptExecutor` `TIM7` (`4`), `EXTI1..3` (`6`).
       - **No P0 async SPI DMA**: `embassy-stm32` `Config::dma_interrupt_priority` defaults to `Priority::P0`; keep **`Spi1Dma` as a synchronous polled PAC driver** (zero DMA IRQ, zero risk of preempting audio).
       - **Critical-section (`PRIMASK`) budget**: `cortex-m/critical-section-single-core` masks audio too on F303 (unlike ChibiOS `BASEPRI=2`). Prefer single-writer `AtomicU32` load/store SPSC byte rings between foreground and `TIM7`, and cap any masked copy at `<= 128 B`.
     - **Thread-Mode Instrument Flow & Single-`MSP` Bottom-of-RAM Stack**: Runs `load_config()` first in `main` (before USB/ADC start), starts `TIM2`/`TIM4`/`TIM7` before `vna_app::boot()`, and executes `vna_app::step()` in Thread mode (`#[cortex_m_rt::entry]`). All foreground `delay()` (incl. `3 ms` H4 PLL settle in `si5351/mod.rs:80`, `200 ms` codec start, `10 ms` SD retries) and ring-space waits are `TIM2`-deadline `WFI` loops with **interrupts enabled** so `TIM7` drains CDC/USART without deadlock. Linker places a **single combined `NOLOAD` `.stack` at `0x2000_0000`** with vector 0 = `__stack_end__`, sized from a real `bound.py` static profile on the Embassy ELF **`+ >= 256 B`** (accounting for up to **4** nested exception levels: `EXTI` [6] -> `TIM7` [4] -> `Audio`/`USB` [3] -> `TIM2`/`TIM4`/`USART1`/`ADC` [2] plus FP lazy stacking, rather than fixing `2,944 B` upfront). Downward overflow below `0x2000_0000` traps immediately with a BusFault/HardFault at `0x1FFF_FFFC` instead of silently corrupting `.data`/`.bss`; `#[cortex_m_rt::pre_init]` paints `0x5555_5555` across `__stack_base__..SP` (below live frame) and zeroes `.ccmram (NOLOAD)`.
     - **Audio DMA (`DMA1_Channel4` IRQ, prio 3)**: Runs directly at interrupt level, snapshotting the completed half-buffer (`audio_dma[half]`) with `HTIF`/`TCIF`/`CNDTR` race checks and invoking `AudioBlockSink` -> `Acquisition::block()` lock-free.

### 3.2 Subsystem-by-Subsystem ChibiOS-to-Embassy Transition Map

| Subsystem | ChibiOS / C Implementation | Embassy Replacement (`embassy-*` / `stm32-metapac`) | Key Transition Invariants & Edge Cases |
|---|---|---|---|
| **Startup, Vectors, Linker** | `ChibiOS` `crt0_v6m`/`v7m`, `vectors.c`, `NANOVNA_STM32_*/STM32*.ld` + `build.rs` patching | `cortex-m-rt 0.7.7` + custom `link_f303.x` (`flash0`/`flash7`/`ram0`/`ram4`) + `invariants.ld` + `embassy_stm32::init(config)` | Preserve flash ceiling (`0x08023800`), DFU RAM exclusion (`0x20009FFC`), `config` symbol alias at `T13_APP + CONFIG_OFFSET`, single `NOLOAD` `.stack` at `0x2000_0000` (sized via `bound.py` + `>= 256 B`, `0x55555555` paint in `pre_init`, `size-report` symbols `__ram0_free__`/`__ram0_end__`/`__stack_base__`/`__stack_end__`), and `.ccmram (NOLOAD)` (`0x10000000`, 8 KiB) containing **only** `GRAPH` (`8,062 B`), explicitly zeroed in `pre_init` (no flash LMA). |
| **Clocks & PLL** | `mcuconf.h` (`stm32_clock_init`): F303 8 MHz HSE x9=72 MHz, USB/1.5=48 MHz, APB1/2=36/72 MHz, I2C1=SYSCLK | `embassy_stm32::Config::rcc` (`Hse` 8 MHz + `Pll` x9, USB `/1.5`) + explicit `FLASH.acr().modify(\|w\| w.set_prftbe(true))` + `RCC.cfgr3().modify(\|w\| w.set_i2c1sw(...))` | **Verified crate behavior**: `embassy-stm32` `f013.rs` sets `FLASH->ACR` `WS2` at 72 MHz but leaves `PRFTBE` unset when `ahb_pre == DIV1` (`board.c:84` sets `PRFTBE`); explicitly set `PRFTBE` and `I2C1SW=SYSCLK` (72 MHz) after RCC init and assert both register bits under Unicorn boot check. |
| **DFU Entry & Reset** | F303 `board_glue.c::vna_dfu` VTOR/MSP ROM jump (`0x1FFF_D800`) | Disable USB, DMA1 CH2/3/4, SPI1/2, I2C1, ADC1/2, TIM2/3/4/7, and NVIC, set `VTOR=0x1FFFD800`, load `MSP`, `cpsie i`, `bx` | Must quiesce `TIM4` (Embassy time driver), `TIM7` (`InterruptExecutor`), `TIM2`, and all DMA channels cleanly before ROM jump. (F072 `pre_init` DFU stays on the retained backend / C firmware.) |
| **Time, Sleep, & `WFI`** | ChibiOS `TIM2` 100 kHz tickless `ST` (`vna_ticks`, `vna_thread_sleep`, `vna_wait_for_interrupt` 1 ms `virtual_timer_t`) | **Stock `embassy-stm32` `time-driver-tim4`** (unused F303 `TIM4`, `mcuconf.h:163`, native `u64` monotonic time + alarms) **+** untouched native 32-bit **`TIM2`** (`ARR=0xFFFF_FFFF` @ 100 kHz) for `BoardClock` (`Monotonic::now() == TIM2->CNT`) & `CCR2` 1 ms `WFI` wake | **Rev 2 simplification (`FEASIBILITY.md` F3 + audit):** Using free `TIM4` for Embassy's `u64` time driver eliminates the custom 32-bit-to-`u64` period-extension driver and its wraparound/coherent-read complexity at **zero extra flash** (stock `gp16` is already inside the `17,872 B` probe), while keeping `TIM2->CNT` 32-bit reads and Unicorn `TIMER+0x24` hooks 100% intact. `wait_for_interrupt()` computes `CCR2 = CNT + 100` inside PRIMASK, `DSB`, `__WFI()`, unmasks, and re-tests; `delay()` runs `TIM2`-deadline `WFI` loops with interrupts enabled. |
| **USB CDC ACM** | `usbcfg.c` + ChibiOS `hal_usb`/`hal_serial_usb` (`SDU1`, `0483:5740`, non-IAD, UID serial, `usb_generation`) | **Patched `embassy-usb 0.6.0`** (`[patch.crates-io]`) over `embassy_stm32::usb::Driver` (`USB_LP_CAN_RX0` prio `3`) + `TIM7` `InterruptExecutor` pump task (1 packet/poll) + single-writer SPSC 64 B RX / 128 B TX rings | **Rev 2 change (`FEASIBILITY.md` F5):** Patch `embassy-usb 0.6.0` instead of writing an 800–1,500 L custom device stack: (1) add `UsbVersion::OneOne = 0x0110` (`builder.rs:14`) and STALL `descriptor_type::BOS` when `bcd_usb < 0x0201` (`lib.rs:723`); (2) insert the 5 B Call Management descriptor in `cdc_acm.rs`; (3) expose explicit `EndpointAddress` (`0x82`/`0x01`/`0x81`) in `CdcAcmClass` (honored by `embassy_stm32::usb::Driver::alloc_endpoint`). Size `config_desc` tightly (`72 B`, `bos_desc` `8 B` — saving `~245 B` RAM vs probe). Drive `PA12` push-pull low 100 ms *before* `Driver::new`; bump `AtomicU32` `usb_generation` on bus events; preserve `Cdc::reset(enabled)` ring flush without re-enumerating. |
| **USART1 Console** | ChibiOS `hal_serial` (`SD1`, `PA9/PA10`, prio 2, 64 B queues, runtime `set_baud`) | `embassy_stm32::usart::BufferedUart` (or PAC IRQ-driven `USART1` ring) with 64 B RX/TX static buffers; reconfigures `BRR` on `Uart::set_baud` | `Uart::set_baud` must preserve `16..=65535` divisor validation, serialize dynamic `BRR` update with active RX/TX ownership, flush RX/TX rings on `reset()`, and support `transmit_serial` blocking until all bytes are queued (`CONSOLE_WRITE_TIMEOUT` applies only to USB). |
| **I2S2 Audio + DMA** | `NANOVNA_STM32_F303/i2s.c` + `board_glue.c` (`SPI2` slave RX, `PB12/PB13/PB15`, `PCMSYNC`, circular `DMA1_Channel4` 96x2 halfwords, `vna_audio_copy`) | **Custom `stm32-metapac` / PAC driver** (`#[interrupt] DMA1_CHANNEL4` prio `3`) | **Verified crate gap**: `embassy-stm32 0.6.0` omits `pub mod i2s` for `stm32f303cc`, and `stm32-metapac 21.0.0` maps `stm32f303cc` `SPI2` to `spi_v3.rs` (missing `I2SCFGR`/`I2SPR` at `+0x1C`/`+0x20`). Use raw register writes to `SPI2` (`+0x1C` = `0x0DB0`, `+0x20` = `0`) + `DMA1_CH4` circular mode, keeping `vna_audio_copy` race checks (`HTIF`/`TCIF`/`CNDTR`). Resolve `PCMSYNC` short-vs-long electrical truth only via M8 scope capture. |
| **SPI1 + DMA (LCD & SD)** | `rust/backend/spi_bus.c` (`PB3/4/5`, `DMA1_CH2/3`, 4 KiB `spi_buffer`, `SourceLoan` drop-wait, F303 CCM bounce/tail) | **Synchronous polled PAC `Spi1Dma`** over `stm32-metapac::SPI1` + `DMA1` CH2/CH3 (zero DMA IRQ) | **Rev 2 decision (`FEASIBILITY.md` C17/F6):** Keep polled PAC DMA so no Embassy async-DMA IRQ runs at default `P0` or reopens cancellation questions. Preserve `SourceLoan` Drop-join (`!CNDTR && !BSY && !RXNE`), bounded timeout, `fill()` 16-bit halfword DMA, error latch + SPI1 RCC reset on fault, F303 `.ccmram` CPU-prefix + `vna_spi_ccm_tail` SRAM bounce, and never clear `DMA1_CH4` (audio) flags. |
| **I2C1 (Si5351 & Codec)** | `board_glue.c::vna_i2c_transfer` + `i2c_v2.c` (`PB8/9`, 255 B `RELOAD`, `STM32_I2C_INIT_T` -> `STM32_I2C_TIMINGR`, `4837afc` 20 ms budget + `PE=0` 3-read reset) | Custom Rust `I2c1Port` over `stm32-metapac::I2C1` (with `embassy_stm32` pin/RCC setup) | `embassy_stm32::i2c::I2c` does not expose dynamic `TIMINGR` switch (`use_working_timing`) or exact `4837afc` `ES0204` spurious `BERR` clear + partial-`RXNE` prefix preservation + 3-read `PE=0` reset. Implementing `I2c1Port` directly on `pac::I2C1` guarantees 20/20 `h4_i2c.py` parity. |
| **ADC (Touch + VBAT) & TIM3** | `adc_v3.c` (F303) + `TIM3` 1 kHz `TRGO` + AWD1 IRQ | `stm32-metapac::ADC1`/`ADC2` + `TIM3` 1 kHz `TRGO` + `ADC1_2` IRQ handler (prio `2`) | `embassy-stm32 0.6.0` lacks `watchdog_v1` support on `adc/f3.rs` (`ADC2` AWD1 + `TIM3_TRGO` `EXT4`), and VBAT needs exact 5 s `VBAT_MEASURE_INTERVAL` cache, `VREFINT_CAL` (`0x1FFFF7BA`), and `<100 -> None`. PAC transliteration gives exact parity. |
| **DAC, GPIO, EXTI, RTC, Flash** | `dac_v1.c`, `gpio_v2.c`, `exti_v1.c`, `rtc_v2.c`, `flash.c` + `vna_flash_program` | `embassy_stm32::dac::DacChannel` (`PA5`), `gpio::Flex`/`Output`, PAC `EXTI` (`PA1/2/3` rising edge prio `6` -> 4-entry timestamp ring), `pac::RTC` (LSE auto-select + LSI fallback + 5 `BKPxR`), `pac::FLASH` halfword verify | Do not use async `ExtiInput` wakers for the synchronous foreground; latch directly into the 4-entry ring. `flash::program` skips implicit erase and enforces erased (`0xFFFF`) check + readback verify. `RTC` reads `TR` before `DR` inside critical section and supports raw BCD + `BKP0R..4R` + 512 Hz `COE`. |
| **Storage / FatFs & C Runtime** | `vna-fatfs` compiling C `FatFs/ff.c` + `ffunicode.c` (`libfatfs.a`), routing `disk_*` to `vna-sd::SdCard`; `libgcc.a` | Keep `vna-fatfs` (calling Rust `SdDisk` over Embassy `Spi1Dma`, zero ChibiOS/`libretained.a`) for writable **exFAT + LFN** parity (`FF_MAX_LFN=22`). On F303, `ffconf_303.h:324` sets `FF_USE_STRINGLIB = 0` so FatFs uses internal `chk_chr`/`mem_*` (no `strchr` needed from `libc_nano.a`); hard-float F303 works with either `libgcc` or `compiler-builtins` for integer division helpers. | `DECISION.md` §3.7 notes no mature `no_std` writable exFAT+LFN crate exists; GCC `8.2.1` stays in the build for `vna-fatfs`. (Only F072's `ffconf_072.h:324` sets `FF_USE_STRINGLIB = 1` requiring `strchr`.) |

### 3.3 Target-Specific Resource Budgets & F072 Disposition (`FEASIBILITY.md` §3)
- **NanoVNA-H4 (`F303`) — Primary Embassy Shipping Target**:
  - **Reproduced Flash Baseline (`9ee62288`)**: **127,448 B** (`17,960 B` free below `145,408 B`). Gross removable board layer is **20,819 B** (`13,972 B` C/ChibiOS + `6,847 B` Rust glue).
  - **Measured Embassy Transport Slice (`FEASIBILITY.md` E-B)**: **17,872 B** (`cortex-m-rt`, `embassy_stm32::init`, `TIM7` `InterruptExecutor`, stock `gp16` time driver, `embassy-usb` CDC-ACM, `BufferedUart`, `Pipe`). Adding PAC drivers (`~5–9 KiB`) yields a candidate estimate of **~130,000–136,000 B** (`9–15 KiB` spare below `145,408 B`, uncertainty `±4 KiB`). Because the upper end approaches a true 10 KiB reserve (**135,168 B** = `145,408 - 10,240`, fixing Rev 1's `135 KiB` arithmetic error), **Probe P3** validates the real full-board link at **M0** before driver milestones begin.
  - **Main SRAM Relief via CCM RAM (`8,192 B` @ `0x1000_0000`)**: Current H4 main SRAM has only **836 B** free (`37,176 B` static + `2,304 B` PSP + `640 B` MSP = `40,120 B` of `40,956 B` below DFU). Moving `GRAPH` (**8,062 B** linked, all-zero init, zero DMA consumers, leaving `130 B` CCM spare) alone into `.ccmram (NOLOAD)` and zeroing `.ccmram` in `pre_init` frees `8,062 B` of main SRAM. With Embassy statics/futures (`~2,180 B` in probe, reducible by `~245 B` with tight USB descriptor buffers) and a generous single `.stack` (e.g., `<= 4,096 B` sized by `bound.py`), main SRAM lands around **~34,800 B of 40,956 B (`~6,100 B` free)**.
- **NanoVNA-H (`F072`) — Full Instrument STOPPED; Headless DEFERRED**:
  - **Full Standalone Instrument (STOP at M0)**: Overflows `98,304 B` by **+28,716 B** at `9ee62288`, while the Embassy transport slice alone (`17,912 B`) exceeds the `~15 KiB` removable board layer. Standalone C (`96,404 B`) remains shipping production firmware indefinitely; dual-target full-image F072 exit criteria are removed from `M1`–`M6`.
  - **Headless F072 (`--features headless`, DEFER)**: Already ships offline on the retained backend at `27,160 B` flash / `12,472 B` static SRAM (`1,464 B` SRAM free). Keep it untouched and green on the retained backend; only build an Embassy headless variant (Probe P7) if the owner explicitly chooses it as a bench proving vehicle on the physical F072 unit (§5 Q3).

### 3.4 Transitional & ChibiOS Decommissioning Strategy (`FEASIBILITY.md` F2)
1. **Parallel Package/Binary Split at M0**: Today both board packages share `[[bin]] path = "../retained.rs"` and `.cargo/config.toml` hard-codes `retained-lld`. Create a parallel Embassy board crate/entrypoint (e.g., `rust/boards/nanovna-h4-embassy` or feature-isolated binary with `rust-lld`) at M0 so **both** the retained ChibiOS H4/headless-H builds and the Embassy H4 build compile and stay green on every commit through M8.
2. **Oracle & Simulator Continuity**: `vna-core`, `vna-drivers`, `vna-sd`, `vna-app`, `vna-sim`, `tests/host-sim` (both F072 and F303 `S0_h4`/`S0_h4_rle8`), `tests/target-emu`, and `tests/reference-c*` keep their existing contracts untouched; never regenerate fixtures from Embassy output.
3. **Offline Default Flip (M7) vs Backend Retirement (M9 — Post-M8 Hardware Pass Only)**:
   - At **M7**, flip offline default/CI checks for H4 to Embassy and update `docs/rust-port/*`, while **retaining `rust/backend/` and `rust/boards/retained*` intact and green** as the shipping fallback.
   - Only at **M9** — after **M8 physical bench qualification passes** on a real NanoVNA-H4 — tag the final green retained-backend commit and retire ChibiOS/`rust/backend/` for H4. Keep `rust/checks/c-baseline` + `ChibiOS.7z` unpacking **solely** for offline reference oracles (`tests/reference-app`, `tests/reference-c`).

---

## 4. Ordered Milestones: Scope, Deliverables, & Objective Verification

### M0 — Governance, Baseline Re-Pin, Parallel Split, & Go/No-Go Probes (`P1`/`P3`/`P4`/`P6`)
- **Scope**:
  - **Governance & Scope Decisions**: Obtain owner answers to §5 `Q1`–`Q5`; write `DECISION.md` revision 6 (explicitly superseding rev 5's hardware-first deferral while keeping the retained backend as shipping fallback until M8 bench pass); formally record **F072 full-instrument STOP** (standalone C stays production) and **F072 headless DEFER** (stays green on retained backend).
  - **Baseline Re-Pin & Dependency Lock**: Re-pin all baseline sizes to `HEAD` (`127,448 B` H4, `27,160 B` headless H, 24 linked scenarios) and confirm existing landed suites (`H4-DMA-recovery`, `H4-stack-current`, `h4_{exfat,touch}`, `instrument_{flash,rf}`, F303 `S0_h4`/`S0_h4_rle8`, `headless_*`) stay green as regression gates. Pin and lock Embassy dependencies (`embassy-executor 0.10.0`, `embassy-stm32 0.6.0` with `time-driver-tim4`, `embassy-time 0.5.2`, `embassy-sync 0.8.0`, patched `embassy-usb 0.6.0`, `embassy-futures 0.1.2`, `stm32-metapac 21.0.0`, `cortex-m-rt 0.7.7`, completing one online `cargo fetch` for `embassy-time-queue-utils` so offline `--locked` builds work) and add the minimal `[patch.crates-io]` `embassy-usb 0.6.0` patch.
  - **Parallel Board Split & Provenance**: Split board packages/entrypoints so Embassy (`rust-lld`) and retained (`retained-lld`) binaries coexist and stay green on every commit. Update `rust/checks/size-report` to print package/feature/linker provenance on every report.
  - **Early Go/No-Go Probes (Mandatory M0 Exits Before Driver Work — `FEASIBILITY.md` §7)**:
    - **P1 (USB descriptor patch proof):** Host test driving patched `embassy-usb` `Builder` with a dummy `Driver` verifies byte equality against `usbcfg.c` (18 B device with `bcdUSB 0x0110`, 67 B config with Call Management descriptor, EP addresses `0x01`/`0x81`/`0x82`, BOS STALL for `< 0x0201`, `"400"` & 12-char UID serials).
    - **P3 (Full-board slice link — moved from M6!):** Link real `vna-app --features instrument` against driver-shaped board stubs (real call shapes/buffers, `time-driver-tim4`, patched `embassy-usb`, `.ccmram` `GRAPH`, bottom `.stack`) to prove H4 fit before spending weeks on M1–M5.
    - **P4 (Early single-MSP stack bound):** Run `bound.py` on the P3 ELF (all 4 nesting levels: `EXTI` -> `TIM7` -> `Audio`/`USB` -> `TIM2`/`TIM4`/`USART1`/`ADC` + FP stacking) to size `.stack = bound + >= 256 B`.
    - **P6 (CCM/linker negative tests):** Extend `storage-boundary` to verify flash > `0x0802_3800` fails, DMA symbol forced into `.ccmram` fails, and `.ccmram` holds only `GRAPH`.
- **Deliverables / Files Touched**:
  - `docs/rust-port/DECISION.md` (rev 6), `rust/Cargo.toml`, `rust/Cargo.lock`, `rust/patches/embassy-usb/`, `rust/boards/nanovna-h4-embassy/` (or parallel Embassy crate), `rust/.cargo/config.toml`, `rust/checks/size-report`.
- **Exit Criteria & Objective Verification**:
  - Retained baseline gates stay green (`rust/run check`, `rust/run check-headless`, `tests/reference-c-h4-4837afc/run.sh check`, `tests/host-sim/run check`).
  - **P1** descriptor byte-audit passes 100%; **P3** H4 Embassy slice links at **`<= 135,168 B`** flash (true 10 KiB reserve below `145,408 B`, or owner-approved reserve in bytes) with **`>= 2,048 B`** main-SRAM margin after `.stack`; **P4** sizes `.stack` with `>= 256 B` margin; **P6** passes 3/3 negative/CCM cases.

### M1 — Startup (`cortex-m-rt`), Linker Layout, Clocks/RTC, `TIM4`+`TIM2` Clocks, Flash, DFU, & NVIC Priorities
- **Scope**:
  - Implement H4 custom `link_f303.x` (`flash0` `145,408 B` @ `0x0800_0000`, `flash7` @ `0x0802_3800`, `ram0` `0x2000_0000` len `0x9FFC`, `ram4` 8 KiB @ `0x1000_0000`) + `invariants.ld` asserting `config` alias (`T13_APP + CONFIG_OFFSET`), `.ccmram` containing exclusively `GRAPH` (`8,062 B`), and bottom-of-RAM `NOLOAD` `.stack` sized from P4 (`__stack_base__`/`__stack_end__`, `__ram0_free__`/`__ram0_end__`). Paint `0x5555_5555` across `__stack_base__..SP` (below live frame) and zero `.ccmram` in `#[cortex_m_rt::pre_init]`.
  - Configure `embassy_stm32::Config::rcc` (8 MHz HSE x 9 = 72 MHz, APB1/2 = 36/72 MHz, USB `/1.5` = 48 MHz), explicitly enable `FLASH.acr().modify(|w| w.set_prftbe(true))` and `RCC.cfgr3().modify(|w| w.set_i2c1sw(...))` (`I2C1=SYSCLK`). Run `load_config()` first in `main` before USB/ADC start.
  - Wire stock `time-driver-tim4` for Embassy `u64` time/alarms and untouched 32-bit `TIM2` (`ARR=0xFFFF_FFFF` @ 100 kHz) for `BoardClock` (`now() == TIM2->CNT`, interrupts-enabled `TIM2`-deadline `delay()`, and `wait_for_interrupt()` arming `CCR2 = CNT + 100` inside PRIMASK + `DSB` + `__WFI()`). Explicitly call `NVIC::set_priority` on **every** IRQ before enable (`TIM2/TIM4/USART1/ADC1_2 = 2`, `DMA1_CH4/USB_LP_CAN_RX0 = 3`, `TIM7 = 4`, `EXTI1..3 = 6`).
  - Implement `FlashPort` (`Flash` + `ProgramFlash`, halfword verify without implicit erase), `RtcPort` (`TR`-before-`DR`, LSE auto-select + LSI fallback, `BKP0R..4R`, 512 Hz `COE`), and F303 `System::enter_dfu()` (quiesce USB, DMA1 CH2/3/4, SPI1/2, I2C1, ADC1/2, TIM2/3/4/7, NVIC -> `VTOR`/`MSP` jump to `0x1FFF_D800`).
- **Deliverables / Files Touched**:
  - `rust/boards/nanovna-h4-embassy/{link_f303.x,invariants.ld,src/{clock.rs,flash.rs,rtc.rs,system.rs,lib.rs}}`.
- **Exit Criteria & Objective Verification**:
  - Adapted `rust/checks/storage-boundary` (P6) passes 3/3 (flash overflow, DMA-in-CCM rejection, `GRAPH`-only CCM).
  - Adapted Unicorn `rust/checks/boot.py` verifies `Reset_Handler` -> `pre_init` (`.ccmram` zeroed, stack painted) -> `PRFTBE` & `I2C1SW` register bits -> **explicit NVIC priority register assertions** for every IRQ -> 32-bit `TIM2` (`TIMER+0x24`) advance + `CCR2` wakeup -> `enter_dfu()` clean quiesce/jump -> flash erase/program/readback.

### M2 — Patched `embassy-usb` CDC-ACM & `USART1` Transport (`Cdc`, `Uart`, `DisplayOutput`)
- **Scope**:
  - Run patched `embassy-usb 0.6.0` CDC-ACM over `embassy_stm32::usb::Driver` (`USB_LP_CAN_RX0` prio `3`, CAN clock off) and `USART1` (`PA9`/`PA10` prio `2`, 64 B RX/TX rings, serialized runtime `BRR` `set_baud` with `16..=65535` check) inside the `TIM7` `InterruptExecutor` (prio `4`, started before `vna_app::boot()`, bounded to 1 packet/poll).
  - Size USB buffers tightly (`config_desc` `72 B`, `bos_desc` `8 B`, `control_buf` `64 B`), drive `PA12` push-pull low 100 ms *before* `Driver::new`, update `AtomicU32` `usb_generation` on USB bus events, and bridge foreground <-> `TIM7` via single-writer `AtomicU32` SPSC rings (`64 B` RX / `128 B` TX; any critical-section copy capped at `<= 128 B`). Preserve `Cdc::reset(enabled)` ring flush without re-enumerating, `100 ms` stalled-host timeout with interrupts enabled, and unbounded blocking `Serial::transmit_serial`.
- **Deliverables / Files Touched**:
  - `rust/boards/nanovna-h4-embassy/src/{usb.rs,usart.rs,ring.rs}`.
- **Exit Criteria & Objective Verification**:
  - P1 descriptor byte-audit passes against `usbcfg.c` (18 B device, 67 B config, `0x01`/`0x81`/`0x82`, BOS STALL, `"400"` & 12-char UID serial).
  - Adapted Unicorn `rust/checks/transport.py` passes on the H4 Embassy ELF: CDC connect/echo, `Cdc::reset(enabled)` flush, **full-ring stalled-host 100 ms timeout** + generation-bump recovery, USART1 timeout & baud validation.
  - Add one **un-intercepted endpoint-level USB verification path** (`FEASIBILITY.md` §5.3) so USB bytes flow through `embassy-usb` rather than only forged ring seams.

### M3 — `I2S2`+DMA Audio Subsystem & `I2C1`/v2 (`4837afc` Recovery) + RF Drivers
- **Scope**:
  - Implement `I2s2Audio` PAC driver (`SPI2` `+0x1C = 0x0DB0`, `+0x20 = 0`, `DMA1_Channel4` circular `audio_dma: [[u32; 48]; 2]` in main SRAM, `DMA1_CHANNEL4` IRQ prio `3`), preserving `vna_audio_copy` race detection (`HTIF`/`TCIF`/`CNDTR`/`TEIF`) and `AudioBlockSink` -> `Acquisition::block()`.
  - Implement `I2c1Port` (`PB8`/`PB9`, AF4) directly on `pac::I2C1` implementing `vna_hal::I2c` + `use_working_timing()` with exact `4837afc` H4 recovery (255 B `RELOAD`, 20 ms unified deadline, in-place spurious `BERR` clear, `NACKF`/`ARLO`/`OVR` precedence, partial `RXNE` preservation, `PE=0` + 3-read reset).
- **Deliverables / Files Touched**:
  - `rust/boards/nanovna-h4-embassy/src/{audio.rs,i2c.rs}`.
- **Exit Criteria & Objective Verification**:
  - `rust/checks/h4_i2c.py` + `tests/reference-c-h4-4837afc/py/verify.py` passes **20/20** strict cases + 14 `PE=0` recovery retries + 256/257 `RELOAD` wrap on the Embassy H4 ELF.
  - **P5 (Offline audio-path accounting, honest per `VERIFICATION.md` §3.6):** Unicorn verifies half-buffer copy, `HTIF+TCIF` overrun (`discontinuity=true`), full-IRQ instruction count (entry + copy + gate + `F303Accumulator`) under a frozen cycle model, and a masked-section (`PRIMASK`) census showing modeled processing + max latency `<= 200 µs` (`>= 50 µs` slack to 250 µs). Real µs latency and `PCMSYNC` waveform remain hardware-gated in M8.

### M4 — Polled-PAC `SPI1`+DMA Bus, LCD Panel, Touch ADC+Watchdog, DAC Backlight, & EXTI
- **Scope**:
  - Implement **synchronous polled PAC `Spi1Dma`** (`PB3/4/5`, `PB6` LCD_CS, `PB7` LCD_CD, `PB11` SD_CS, `DMA1_CH2/3`, `spi_buffer` 4 KiB in main SRAM, **zero DMA IRQ** so nothing runs at Embassy's `P0` default): `SourceLoan` Drop-join (`!CNDTR && !BSY && !RXNE`), bounded timeout + `RCC` `SPI1` reset on fault, 16-bit halfword `fill()`, F303 `.ccmram` CPU-prefix + `vna_spi_ccm_tail` SRAM bounce, never clearing `DMA1_CH4` flags.
  - Implement `Analog` (`pac::ADC1` VBAT CH17/18 with 5 s cache + `pac::ADC2` Touch CH3/4 + `TIM3` 1 kHz `TRGO` `EXT4` `AWD1` IRQ prio `2`), `Pin` (`PA6/7`, `PB0/1`, `PA15` LCD_RST), `DacPort` (`embassy_stm32::dac::DacChannel` `DAC1_CH2` `PA5` 12-bit mask), and `Inputs` (PAC `EXTI1/2/3` rising-edge IRQ prio `6` -> 4-entry timestamped ring with overflow detection).
- **Deliverables / Files Touched**:
  - `rust/boards/nanovna-h4-embassy/src/{spi.rs,adc.rs,dac.rs,gpio.rs,exti.rs}`.
- **Exit Criteria & Objective Verification**:
  - Adapted Unicorn `rust/checks/boundary.py` passes on the Embassy H4 ELF: `start_write` overlap + `Drop` join while `BSY`/RXNE pending, timeout fault latch + CS high + `0xFF` reads, F303 CCM transmit bounce, DAC 12-bit mask, ADC VBAT `<100 -> None` + offset, AWD mask on IRQ, EXTI 4-entry ring overflow, and assertion that `DMA1_CH2/3` NVIC IRQs remain disabled.

### M5 — SD Card + Storage Subsystem (`vna-sd` + `vna-fatfs` on Embassy SPI1)
- **Scope**:
  - Wire `vna-fatfs` (`disk_initialize/status/read/write/ioctl`, `get_fattime`) directly to Embassy `Spi1Dma` + `vna-sd::SdCard` + `RtcPort::fat_timestamp()`, preserving `HWorkspace::storage()` 2 KiB / 2 KiB split (`FATFS`/`FIL` in upper half `<= 1,952 B`, scratch in lower half) and `SdDisk` scoping without ChibiOS `board_glue.c`.
  - Keep `vna-fatfs` compiling C `FatFs/ff.c` + `ffunicode.c` (`arm-none-eabi-gcc 8.2.1`) for writable **exFAT + LFN** parity (`FF_MAX_LFN=22`). Because `FatFs/ffconf_303.h:324` sets `FF_USE_STRINGLIB = 0`, F303 FatFs uses internal `chk_chr`/`mem_*` and requires no `strchr` from `libc_nano.a`.
- **Deliverables / Files Touched**:
  - `rust/boards/nanovna-h4-embassy/src/sd.rs`, `rust/crates/vna-fatfs/` (hook symbol independence from `libretained.a`).
- **Exit Criteria & Objective Verification**:
  - `cargo test --locked -p vna-sd -p vna-fatfs` and `tests/sd-read/` oracle comparisons pass.
  - Adapted Unicorn SD stack/modal probe (`rust/checks/stack.py`) and `rust/checks/h4_exfat.py` pass on the Embassy H4 ELF: mounts modeled FAT12/FAT32/exFAT volume via `Spi1Dma`, writes/remounts/verifies LFN files, and exercises ACMD41 10 ms retry sleeps cleanly within `.stack`.

### M6 — Full `vna-app` Integration on Embassy, Harness Re-Pointing, & Confirmatory Size/Stack Gates
- **Scope**:
  - Wire `vna_app::{load_config, boot, step}` and `vna_app::Hal` onto the Embassy H4 board runtime (`T13_APP`, `config` symbol alias at `AppState::CONFIG_OFFSET`, `GRAPH` `8,062 B` placed alone in `.ccmram (NOLOAD)` and zeroed in `pre_init`, `MEASUREMENTS`, `spi_buffer` + `audio_dma` in main `.bss`).
  - Re-point all linked verification harnesses (`instrument_stack.py`, `instrument_flash.py`, `instrument_rf.py`, `h4_exfat.py`, `h4_touch.py`) from ChibiOS hooks (`USBD1`/`vna_stream_*`/`chThdSleep`) to Embassy USB/ring hooks, explicitly classifying production-path vs direct-call/intercepted checks (`FEASIBILITY.md` F8).
  - Finalize `rust/checks/size/stack/h4-embassy.toml` (`bound.py` single-`MSP` call-graph profile across all 4 nesting levels) and add `boot`, `transport`, `boundary`, `stack`, `negative`, and `h4_i2c` to an explicit `rust/run check-embassy` gate (and close the `rust/run check` omission gap).
- **Deliverables / Files Touched**:
  - `rust/boards/nanovna-h4-embassy/src/main.rs`, `rust/checks/{instrument_stack.py,instrument_flash.py,instrument_rf.py,h4_exfat.py,h4_touch.py,size/stack/h4-embassy.toml}`, `rust/run`.
- **Exit Criteria & Objective Verification**:
  - **Confirmatory H4 Flash & RAM Gate (provenance-tagged by `size-report`)**: Flash **`<= 135,168 B`** (true 10 KiB reserve below `145,408 B`, or owner-approved reserve from §5 Q5), DMA buffers strictly in `0x2000_0000..0x2000_9FFC`, `.ccmram (NOLOAD)` holds only `GRAPH` (`8,062 B`), main SRAM free `>= 2,048 B` after `.stack`.
  - **Static & Dynamic Stack Gate (`FEASIBILITY.md` F7)**: Static `bound.py` bound (all 4 nesting levels + FP lazy stacking) + `>= 256 B` fits inside `.stack`, reported separately from linked scenario paint maxima; all **24** linked Unicorn scenarios (`rust/run instrument`) pass on the H4 Embassy ELF (while retained H4 + F072 headless remain green).
  - **Host-Sim Regression Gate**: `tests/host-sim/run check` (F072 + F303 `S0_h4`/`S0_h4_rle8`) passes with zero regressions.

### M7 — Offline Default Flip & Documentation/Matrix Update (No Backend Deletion)
- **Scope**:
  - Flip the offline default H4 build/check target to Embassy while **keeping `rust/backend/` and `rust/boards/retained*` intact, buildable, and green on every commit** as the shipping fallback until M8 physical bench qualification passes (`FEASIBILITY.md` F2).
  - Update `docs/rust-port/{ARCHITECTURE.md,DECISION.md,MATRIX.md,INDEX.md}` to reflect the offline-complete H4 Embassy runtime, keeping hardware cells `BLOCKED` until M8.
- **Deliverables / Files Touched**:
  - `rust/run`, `docs/rust-port/{ARCHITECTURE.md,DECISION.md,MATRIX.md,INDEX.md}`.
- **Exit Criteria & Objective Verification**:
  - `arm-none-eabi-nm` confirms zero `ch*`/`hal*`/`usbcfg*`/`board_glue*` symbols in the H4 Embassy ELF.
  - Both Embassy H4 (`rust/run check-embassy`) and retained H4 + headless F072 (`rust/run check`, `rust/run check-headless`) pass; `rust/checks/c-source-guard` (0 faults) and `rust/checks/matrix` pass.

### M8 — Physical Bench Qualification on NanoVNA-H4 (Hardware-Gated)
- **Scope**:
  - Execute physical bench qualification on NanoVNA-H4 once `hw-h4-absent` and `hw-rust-write-auth` clear, following `docs/rust-port/HARDWARE-HANDOFF.md` procedures. Minimum required bench checklist (`FEASIBILITY.md` §7):
    1. DFU round-trip (`0483:df11` <-> `0483:5740`).
    2. USB CDC enumeration on Linux + Windows hosts, including stalled-reader recovery and reconfiguration.
    3. `I2S2` waveform capture on scope/logic analyzer resolving `PCMSYNC` short-vs-long sync truth and S11/S21 channel/phase association.
    4. `I2C1` electrical timing capture (`0x01545064` -> `0x00AA2841`).
    5. DWT-measured audio IRQ latency, max `PRIMASK` duration, and zero missed half-buffers over `>= 100,000` blocks under concurrent USB + SD + display load.
    6. Stack paint high-water check after soak; CCM write/readback check.
    7. **Save-while-sweeping flash-erase stall interaction** (verifying single-bank flash erase stall vs `100 ms` USB stall contract and RF/DMA recovery).
    8. OSLT sweep accuracy vs stock C firmware and 10-minute picture-viewer idle (`compat-viewer-wait`).
  - Optional exploratory check: `tests/target-emu/run --linked-elf <H4_ELF> --target F303` (exploratory only — not citable for `MATRIX.md` cells).
- **Deliverables / Files Touched**:
  - `docs/rust-port/HARDWARE-HANDOFF.md` (H4 Embassy bench results), `docs/rust-port/MATRIX.md` (hardware cells populated), `docs/rust-port/INDEX.md`.
- **Exit Criteria & Objective Verification**:
  - All offline gates (`tests/reference-c/run.sh check`, `tests/reference-c-h4-4837afc/run.sh check`, `tests/host/run.sh`, `tests/sim-models/check.sh`, `tests/target-emu/run`, `tests/host-sim/run check`, `rust/run check-embassy`) and all M8 physical bench items pass and are recorded in `MATRIX.md`.

### M9 — ChibiOS & `rust/backend/` Retirement (Post-M8 Hardware Pass Only)
- **Scope**:
  - Tag the final green retained-backend fallback commit.
  - Retire `rust/backend/` (`board_glue.c`, `spi_bus.c`, `Makefile`, `retained-lld`), `rust/boards/retained.rs`, `rust/boards/retained/*`, and ChibiOS compilation from `rust/boards/build.rs` for H4 (if F072 headless stays on the retained backend per §5 Q3, scope removal to H4 or migrate headless F072 via Probe P7 first).
  - Retain `rust/checks/c-baseline` + `ChibiOS.7z` unpacking **solely** for offline reference oracles (`tests/reference-app`, `tests/reference-c`), never linked into firmware.
- **Deliverables / Files Touched**:
  - Remove retired `rust/backend/` / `rust/boards/retained*` files (per Q3 scope); update `rust/boards/build.rs`, `rust/.cargo/config.toml`, `rust/run`, `docs/rust-port/*`.
- **Exit Criteria & Objective Verification**:
  - Full offline suite + `rust/checks/c-source-guard` + `rust/checks/matrix` pass after retirement with zero ChibiOS sources linked into H4 firmware.

---

## 5. Owner Decisions Required Before M0 Starts (`FEASIBILITY.md` §8)

1. **Q1 — Supersede `DECISION.md` rev 5 hardware-first deferral now?** *Recommended:* Yes (rev 6), **iff** M9 keeps the retained backend as shipping fallback until M8 bench passes.
2. **Q2 — Keep byte-exact USB descriptors via `[patch.crates-io]` `embassy-usb 0.6.0` fork, or relax to stock `embassy-usb`?** *Recommended:* Keep byte-exact via the small patch (verified by P1); revisit only if upstreaming/rebasing becomes costly.
3. **Q3 — Confirm F072 disposition:** Standalone full Rust F072 is stopped (C remains production). Defer Embassy headless F072 for now? *Recommended:* Yes — defer headless F072 unless wanted as an Embassy proving vehicle on the existing physical F072 unit (Probe P7).
4. **Q4 — Accept C FatFs (`vna-fatfs`) + GCC `8.2.1` remaining in the build?** *Recommended:* Yes ("ChibiOS-free / pure-Rust board layer", not "C-free"); a writable `no_std` exFAT+LFN rewrite is a separate decision.
5. **Q5 — Confirm H4 flash reserve target:** Hold a true **10 KiB reserve** (`<= 135,168 B` below `145,408 B`) at Probe P3 / M6, shrinking driver choices before shrinking the reserve if P3 lands at `136–140 KiB`.
