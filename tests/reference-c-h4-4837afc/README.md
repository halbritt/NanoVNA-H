# Source-Pinned Later-C (`4837afc`) NanoVNA-H4 RF/DMA Recovery Oracle

Explicitly versioned offline reference oracle for the five later-C carry-forward RF/DMA recovery revisions on **NanoVNA-H4 (`NANOVNA_F303`)**: `f091a82`, `95247c4`, `c373b72`, `0a0134a`, and `5e425ac`.

- **Pinned C source**: `4837afc9748ef1850fb997988d2f70001d916ee9` (release `1.2.50-h1`, tree `8e81689fb06cd855bce55076b574ec30bb1f3799`, verified listing SHA-256 `b31bda249d07b31781be4e0897513c0efcb4abb7ca0c19ce9d6046834610ac02` in `c-4837afc.pin`).
- **Baseline isolation**: Completely separate from `rust/checks/c-baseline.pin` (`cb6427c9c20002ebe26efd55808e50daee837bce`), `tests/reference-c/`, `tests/host/`, and active Rust firmware crates.
- **No hardware use**: 100% offline host C11 + non-recovering UBSan (`-fsanitize=undefined -fno-sanitize-recover=all`), built directly from the verified read-only `4837afc` archive under `~/.cache/build/nanovna-rust-port/c-4837afc/`.

## Commands

```sh
tests/reference-c-h4-4837afc/run.sh check     # 2 clean deterministic runs + fixture/manifest check + 2 pos / 19 neg controls
tests/reference-c-h4-4837afc/run.sh regen     # rebuild fixtures/*.json and fixtures/MANIFEST.json
tests/reference-c-h4-4837afc/run.sh controls  # run positive and 19 executable negative controls
python3 -B tests/reference-c-h4-4837afc/py/verify.py \
  --fixture tests/reference-c-h4-4837afc/fixtures/h4-4837afc-rf-dma-recovery.json \
  --candidate <candidate.json>
```

## Governing Signals & State Machine (`4837afc`)

1. **DMA / Capture Recovery State (`main.c:168-179, 328-368, 456-477`)**:
   - `recovery_grid`: `RECOVERY_IDLE (0)`, `RECOVERY_DISPLAY_GRID (1)`, `RECOVERY_FROZEN_GRID (2)`, `RECOVERY_VERIFY_DMA (3)`.
   - `sweep_capture_unavailable()` is `true` **only** for `RECOVERY_DISPLAY_GRID` and `RECOVERY_FROZEN_GRID`.
   - `RECOVERY_VERIFY_DMA` keeps coherent frozen/imported or paused frequency-domain data readable (`data 0/1`, plot, markers, existing-channel frequency export), while gating physical acquisitions (`scan`, `scan_bin`, `dump`, `cal load/open/short/thru/isoln`, UI cal menu) with `"Acquisition unavailable\r\n"`.
   - `recovery_dma_ready`: set to `true` **only** by `i2s_lld_serve_rx_interrupt(flags)` when `(flags & (STM32_DMA_ISR_TCIF | STM32_DMA_ISR_HTIF)) != 0` and `wait_count == 0` while `recovery_grid != RECOVERY_IDLE`. Cleared on failed bounded retry/verification (`remeasure_import_grid` / `verify_import_dma`).
   - `mark_imported_sweep()` (`95247c4`): preserves pending recovery by transitioning any non-idle `recovery_grid` to `RECOVERY_VERIFY_DMA` (never `RECOVERY_IDLE`).
   - `invalidate_sweep_capture()`: transitions any non-idle `recovery_grid` to `RECOVERY_DISPLAY_GRID` (e.g. `resume` during `RECOVERY_VERIFY_DMA`), clears `capture_flags = 0`, `p_sweep = 0`.
2. **Incomplete Capture Suppression (`f091a82`, `95247c4`, `5e425ac`)**:
   - While `sweep_capture_unavailable()`: `data 0/1`, `scan`, `scan_bin`, `dump`, `freq` reply `"Trace unavailable\r\n"` (`data 2..6` cal slots remain readable); `cal load..isoln` replies `"Acquisition unavailable\r\n"`; `draw_all()` skips `plot_into_index()` and renders `"Trace unavailable"`; `toogleStoredTrace`, `marker_search`, `marker_search_dir`, `touch_pickup_marker`, `menu_auto_scale_cb`, `UI_MARKER_EDELAY` are suppressed; `prepare_touchstone_export()` returns `TOUCHSTONE_UNAVAILABLE` with 0 SD mounts/writes.
   - While `RECOVERY_VERIFY_DMA` (paused generator or imported file): `prepare_touchstone_export()` returns `TOUCHSTONE_READY` for already-measured frequency-domain channels, and returns `TOUCHSTONE_UNAVAILABLE` (0 SD I/O, 0 DMA waits) for missing channels or `DOMAIN_TIME` exports that would require live reacquisition (`5e425ac`).
   - Note: `docs/rust-port/COMPAT.md` RF wire replies remain pinned to `cb6427c` until a separate lead decision adopts `"err: i2c"`, `"Trace unavailable"`, and `"Acquisition unavailable"` on the Rust wire.
3. **Coordinated RF I2C Failure & Recovery (`c373b72`, `0a0134a`, `5e425ac`)**:
   - `i2c_v2.c`: one shared `MS2ST(20)` (`2000` ticks) deadline covers `BUSY`, all TX/RX bytes, repeated `START`, `TC`, and `STOPF`. Master-mode `I2C_ISR_BERR` clears `I2C_ICR_BERRCF` without aborting or extending the deadline (ES0204 §2.5.7 / ES0223 §2.11.8). `NACKF` (including late final-byte NACK on `STOPF`), `ARLO`, `OVR`, or timeout clears `CR1.PE` and performs 3 APB reads of `CR1` (RM0316).
   - `rf_i2c_failed`: latches on first failed `rf_i2c_write()` and short-circuits remaining register writes (`si5351_init` / `tlv320aic3204_init` / `program_frequency`). On band-change failure, `si5351_reset_cache()` clears `current_freq = 0`, `current_band = 0`; `si5351_get_frequency()` returns `0`.
   - `thread1_loop_step()` handles `rf_i2c_failed` **without waiting for a DMA IRQ** (since Si5351 clocks the codec): enters `RECOVERY_VERIFY_DMA` if paused or frozen (else `RECOVERY_DISPLAY_GRID`), clears `rf_i2c_failed` & `recovery_dma_ready`, switches to `STM32_I2C_INIT_T`, runs `si5351_init()` (`set_gain=false`, `current_band=0`), runs `tlv320aic3204_init()` (`reset_codec` -> if `!rf_i2c_failed`, sleeps `MS2ST(1)+1` -> `conf_data` + `conf_data_unmute`), sleeps `200 ms` **only if `!rf_i2c_failed`**, restores `STM32_I2C_TIMINGR`, replays `si5351_set_power(current_props._power)` using independent `requested_freq` when paused in `RECOVERY_VERIFY_DMA`, then sleeps `10 ms`.
   - `cal_collect()` aborts before mutating `cal_status`/`cal_frequency0`/`cal_data` on sweep failure and restores `config._bandwidth`.
   - `power` (and `port` if enabled) carries `CMD_BREAK_SWEEP` so `thread1_loop_step()` services it before starting a sweep or recovery (`0` WFI calls).

## Exact H4 (`NANOVNA_F303`) Timing & Bus Constants

| Parameter | H4 (`NANOVNA_F303`) Value | F072 Comparison | Source at `4837afc` |
|---|---|---|---|
| `CH_CFG_ST_FREQUENCY` | `100,000 Hz` (`10 µs/tick`) | same | `chconf.h:51` |
| `SWEEP_POINTS_MAX` / `POINTS_COUNT_DEFAULT` | `401` / `101` | `101` / `101` | `nanovna.h:144,165,283,295` |
| `AUDIO_ADC_FREQ` / `AUDIO_SAMPLES_COUNT` | `192,000 Hz` / `48` | `192,000 Hz` / `48` (same at `4837afc`) | `nanovna.h:129,134,150,155` |
| `DSP_BUFFER_TICKS` | `25` ticks (`250 µs`) | `25` ticks (`250 µs`, same at `4837afc`) | `main.c:1351` |
| `wait_sweep_dsp` deadline | `ready_time + dsp_wait_reset*25 + 2000` | same expression (`ready_time` still differs via board settle delays below) | `main.c:1358` |
| `DELAY_SWEEP_START` / `DELAY_BANDCHANGE` / `DELAY_CHANNEL_CHANGE` | `200` / `300` / `20` ticks | `50` / `500` / `20` ticks | `nanovna.h:441-443,451-453` |
| `STM32_I2C1_CLOCK` / `STM32_I2C_SPEED` | `72 MHz` / `900 kHz` | `48 MHz` / `900 kHz` | `NANOVNA_STM32_F303/mcuconf.h:66`, `nanovna.h:205` |
| `STM32_I2C_INIT_T` / `STM32_I2C_TIMINGR` | `0x01545064` / `0x00aa2841` | `0x50330309` / `0x00aa171e` | `hardware.h:70,76` |
| I2Cv2 single shared deadline | `MS2ST(20)` = `2000` ticks | same | `i2c_v2.c:43` |
| AIC3204 post-reset / startup / RF retry / DMA wait | `101` ticks / `200 ms` / `10 ms` / `1 ms` | same (`31` H4 codec writes) | `tlv320aic3204.c:363`, `main.c:357,361,372` |

## Fixtures & Executable Controls

- `fixtures/h4-4837afc-i2c-v2.json`: **20 cases** (`tx_normal_wrap`, `rx_repeated_start`, `rx_only_single_start`, `invalid_len_rejected`, 5 single-phase 20 ms timeouts, `timeout_stopf_20ms_rx_zero`, `timeout_rxne_20ms_partial_prefix`, cumulative `shared_single_deadline_busy_then_txis`, 3 spurious `BERR` cases, 5 late final-byte `NACKF`/`ARLO`/`OVR`/`TC` fault cases). Every `i2c_receive` caller buffer is pre-filled with non-zero sentinel `0xaa` (`constants.rx_buf_sentinel`), and every case emits ordered `start_events` (`addr_7bit`, `dir`, `nbytes`, `autoend`), `tx_bytes`, `rx_buf_init`, `rx_buf_after`, `rx_bytes` (actual received prefix written into the caller buffer, capturing pinned C's `["0x78"]` on `timeout_stopf_20ms`, `["0x00"]` vs untouched `["0xaa"]` on `timeout_stopf_20ms_rx_zero`, and `["0x00"]` / `["0x00", "0xaa"]` on `timeout_rxne_20ms_partial_prefix`), and (for all 14 `PE=0` fault/timeout cases) the structured post-`PE`-reset `recovery_retry` transfer.
- `fixtures/h4-4837afc-rf-dma-recovery.json`: **9 end-to-end scenarios** covering `f091a82` (frozen S1P `bw=511` 15,050-tick retry, 401-pt CAL mid-grid stall & 802-sample recovery, partial CAL uncalibrated 101-pt fallback), `95247c4` (valid S2P under `RECOVERY_VERIFY_DMA` paused & resumed), `c373b72` + `0a0134a` (boot/band-change coordinated recovery & sleep skipping, paused 40/50 MHz + power-3 replay, mid-sweep `scan_bin` + `cal_collect` preservation), and `5e425ac` (paused CH0 export vs missing-CH1 / time-domain suppression, `power` `CMD_BREAK_SWEEP` zero-WFI preemption).
- `fixtures/MANIFEST.json`: strictly checked by `py/verify.py --manifest` against schema, target, pinned `4837afc` commit/tree/listing, and the fixed 16-file set covering pin, `pin-source.sh`, `run.sh`, all 4 H4 stubs, all 5 oracle C sources/headers, `py/verify.py`, `py/controls.py`, and both JSON fixtures.
- `py/controls.py`: **2 positive controls** + **19 executable negative controls** (`M1`–`M4`, `M13`, `M16`–`M17` C overlays including `M13_repeated_start_wrong_addr`, `M16_discard_rx_byte_on_stopf_timeout`, and `M17_zero_rx_buf_on_timeout`; `M5`–`M9`, `M14`–`M15`, `M18`–`M19` CLI judge controls covering scalar drift, `true->1`, `1->1.0`, duplicate JSON keys, missing fields, repeated-START address drift, `recovery_retry` failure, discarded `STOPF` RX byte, and received zero vs untouched sentinel; `M10`–`M12` CLI manifest controls covering wrong target, false tree/listing, and empty `files`).

## Physical H4 Hardware Measurement Boundary

The offline C oracle proves state transitions, tick budgets, suppression rules, and register sequences deterministically, but the following require physical NanoVNA-H4 (STM32F303) hardware measurement (currently blocked by `hw-h4-absent`):

1. **F303 `I2C_TIMINGR` electrical validity**: In `hardware.h:70`, `STM32_I2C_INIT_T = STM32_I2C_TIMINGS(0, 20, 20, 80, 100) = 0x01545064` overflows 4-bit `SCLDEL`/`SDADEL` fields into bits `[24:20]`; real STM32F303 I2C1 bus waveform, pull-up rise time, clock stretching, and ES0204 §2.5.7 spurious `BERR` occurrence require physical bus probing.
2. **Real RF analog settling & codec startup**: Whether `MS2ST(1)+1` (`1.01 ms`) post-reset, `200 ms` codec startup, and `DELAY_SWEEP_START`/`DELAY_BANDCHANGE` (`2 ms`/`3 ms`) yield clean first samples and stable Si5351A CW output after a real bus fault + paused replay.
3. **Real I2S DMA clock restart**: Actual `HTIF`/`TCIF` interrupt arrival latency after Si5351A stops and restarts the `AUDIO_CLOCK_REF` feed into TLV320AIC3204, and whether `20 ms` margin holds under live ChibiOS tickless TIM2 (`CH_CFG_ST_TIMEDELTA=2`) + USB/EXTI IRQ load.

## Execution & Mock Boundaries

- **`src/i2c_v2_oracle.c`**: compiles unmodified `4837afc:i2c_v2.c` against a host register struct (`CR1`, `CR2`, `TIMINGR`, `ISR`, `ICR`, `TXDR`, `RXDR`) with scripted ISR flags (`BUSY`, `TXIS`, `TC`, `RXNE`, `STOPF`, `NACKF`, `BERR`, `ARLO`, `OVR`), multi-byte `rx_feed` delivery, caller RX buffer `0xaa` sentinel pre-fill (`rx_buf_init`/`rx_buf_after`/`rx_bytes`), a deterministic 1-tick-per-poll synthetic clock (`oracle_now()`), and explicit `PE=0` APB read counting (`pe_low_apb_reads`). On `PE=0` reset before `run_clean_retry()`, `regs.ISR` is cleared to match RM0316 peripheral reset semantics.
- **`src/rf_dma_recovery_oracle.c`**: compiles unmodified `4837afc` `common.c`, `chprintf.c`, `dsp.c`, `data_storage.c`, `si5351.c`, `tlv320aic3204.c`, `main.c`, `plot.c`, `ui.c` (and `vna_modules/vna_browser.c`) under `-DNANOVNA_F303`.
  - **I2C boundary (`src/h4_mocks_rf.h`)**: injects transaction pass/fail above `i2c_v2.c` at `i2c_transfer()`, recording `i2c_set_timings()`, Si5351 register writes, codec reset-to-config tick delta, and real `tlv320aic3204_select()` channel writes (`page 1, reg 0x37`).
  - **DMA / tick / IRQ boundary (`src/h4_mocks_rf.h`, `stubs/ch.h`)**: calls real `i2s_lld_serve_rx_interrupt(flags)` for callback gating (`0`, `HTIF`, `TCIF`) and half-buffer delivery (`g_deliver_dma`), injects deterministic DSP accumulators when `wait_count` drains, and advances `host_systime` deterministically in `chThdSleep(ticks)` / `chThdSleepMilliseconds(ms)` / `chThdSleepMicroseconds(us)` hooks.
  - **Host substitutes (`src/h4_mocks_io.h`)**: FatFs (`f_mount`/`f_open`/`f_read`/`f_write`/`f_lseek`/`f_close`), LCD log/message-box capture, and stub `fft()` (deterministic `9.0f`/`-9.0f` output) substitute for physical peripherals.

## Provenance & Inherited Sources

- **Inherited host stubs & register/harness plumbing** (upstream `4837afc:tests/host/`, shared Git author `halbritt`; individual model attribution of upstream `tests/host/` commits is unverified):
  - `stubs/{ch.h,chprintf.h,hal.h,halconf.h}` adapted from `4837afc:tests/host/stubs/` (modified by `agent-3641` / `gemini-4-neon-xhigh` for F303 `STM32_I2C1_CLOCK=72`, `BOARD_NAME="NanoVNA-H4"`, and `HOST_CUSTOM_SLEEP_HOOK`).
  - Core register-model loop in `src/i2c_v2_oracle.c` adapted from `4837afc:tests/host/test_i2c_v2.c` (extended by `agent-3641` with F303 `hardware.h` 72 MHz timing constants, cumulative multi-phase deadline test, `pe_low_apb_reads`, RX-only case, ordered `start_events` / `tx_bytes` / `rx_bytes` / `recovery_retry` validation and JSON output).
  - Firmware include/mock structure in `src/h4_includes.h`, `src/h4_mocks_io.h`, `src/h4_mocks_rf.h` adapted from `4837afc:tests/host/test_wi7_save_export_import.c` and `test_wi5_synth_ranges.c` (adapted by `agent-3641` for unified `-DNANOVNA_F303` compilation, exFAT `fs_file` 8-byte alignment, real `tlv320aic3204.c` channel sniff, and exact sleep-tick/ms logging).
  - Read-only archive verification pattern in `pin-source.sh` modeled on `rust/checks/c-baseline` (`agent-3617`, `BASELINE-PIN`), specialized to `4837afc` by `agent-3641`.
- **Newly authored by `agent-3641` (`gemini-4-neon-xhigh`)**: `src/rf_dma_recovery_oracle.c`, `py/verify.py`, `py/controls.py`, `run.sh`, `c-4837afc.pin`, `fixtures/*`, and `README.md` (with review fixes addressing `agent-3615` / `gpt-6.2-sol` review `a8394938` v1 and the `agent-3611` / `agent-3610` `STOPF` RX buffer prefix finding at `b71e82f`).
