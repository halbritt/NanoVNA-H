# User interface (task T08c)

Rust port of `ui.c` and of the UI half of `vna_modules/vna_browser.c`. C locators name the baseline `cb6427c`.

Status: milestone M0. The menu tree, the menu engine, the lever and touch state machines and the dispatch of `ui_process` are ported. Menu drawing, the callbacks, the keypad, the normal mode and the browser are the `pending_*` methods of `Host` and come with M1 to M3.

## Size split of ui.o

`ui.o` holds `ui.c`, `icons_menu.c` and `vna_browser.c`. The table at the end of this file lists every input section of `ui.o` in the two baseline images, with its owner. Reproduce it with `tests/t08c_size/split.py` (it reads `H.map` and `H4.map` of the pinned C build under `~/.cache/build/nanovna-rust-port/t03-cb6427c`).

| Owner | H flash | H4 flash | Content |
|---|---:|---:|---|
| UI | 17,646 | 17,614 | Everything of T08c that no other task shares |
| shared | 1,647 | 1,676 | `ui_save_file`, `browser_key_press`, `browser_draw_page` with their strings |
| T09b | 3,397 | 3,367 | File formats, loaders and savers, `file_opt`, `sd_findnext`, `sd_close_file` |
| ui.o | 22,690 | 22,657 | |

Static RAM of `ui.o`: 77 B on both boards (`kp_buf` is 19 B on both).

The three shared functions each hold code of both tasks:

- `ui_save_file` (ui.c:2170; 328 B and 61 B of strings on H). T09b names, creates, writes and closes the file. The UI owns the measurement claim, the console claim, the sweep pause, the redraw before a screenshot and the message box.
- `browser_key_press` (vna_browser.c:268; 840 B and 96 B of strings on H) contains `browser_open_file` and `browser_run_file_io`. T09b selects, deletes and loads the file (`files::browser`). The UI owns the keys, the claims, the message box and the viewer loop.
- `browser_draw_page` (vna_browser.c:215; 296 B and 26 B of strings on H). T09b reads the directory page. The UI draws the buttons, the page line and the NO CARD box.

The split inside these functions is not measured. With about half of each on either side, the UI base is about 18,500 B on H; the limits are 17,646 B and 19,293 B.

The total is 132 B above the `ui.o` row of BASELINE.md on both boards (22,558 and 22,525). The cause is not established; `button_icons` is 132 B.

## Size of the ported part (M0)

`tests/t08c_size/measure` builds a probe that exports the entry points of this module, and compares it with the C symbols it replaces. Run on 2026-12-08:

| | H (thumbv6m) | H4 (thumbv7em) |
|---|---:|---:|
| Rust code | 1,904 | 1,842 |
| Rust tables (`ITEMS` 1,208, `LABELS` 1,647) | 2,855 | 2,855 |
| C code, 22 functions | 1,820 | 1,772 |
| C menu tables and `menu_stack` | 2,960 | 3,040 |
| C label strings (not a separate symbol) | about 1,650 | about 1,650 |

- The Rust code includes 112 B (H) of forwarding wrappers that exist only in the probe, and 108 B that find the end of a label, which C does not need. It does not yet include the two SD card retry notices of `ui_process` or the two interrupt entry functions (32 B in C; they belong to the image glue).
- The C labels are part of the 1,813 B of file-scope strings of `ui.o`. The Rust label block holds the same strings with shared tails, so the C share is close to 1,647 B.
- The probe links no `core::panicking` and no `core::fmt` symbol; `measure` fails if it does. Runtime helpers on H: `__aeabi_idiv`, `__aeabi_uidiv`, which the image has in any case.
- One table serves both boards. The eight items that only the H4 has cost 32 B and one label in the H image.

## Wait list

Every loop of the C UI that waits for input or for time. "Sleeps" is a thread sleep in C, during which its console thread runs. "Spins" is a loop without a sleep, which relies on the higher priority of the console thread. In Rust each pass calls `Host::wait`, the one service point; a pass in which C spins waits `IDLE_WAIT` (1 ms).

| C loop | C | Rust wait per pass | Milestone |
|---|---|---|---|
| `btn_check` debounce, ui.c:262-267 | sleeps 2 ms | 2 ms, `input::btn_check` | M0 |
| `btn_wait_release`, ui.c:286-320 | sleeps 10 ms | 10 ms, `input::btn_wait_release` | M0 |
| `touch_wait_release`, ui.c:517-520 | spins | `IDLE_WAIT`, `input::touch_wait_release` | M0 |
| `ui_message_box`, ui.c:570-572 | sleeps `delay` once, or 50 ms a pass until a click or a touch | the same times | M1 |
| `getTouchPoint`, ui.c:582 | `touch_wait_release` | as above | M2 |
| `ui_touch_draw_test` outer loop, ui.c:630-643 | spins | `IDLE_WAIT` | M2 |
| `ui_touch_draw_test` drag loop, ui.c:634-641 | sleeps 50 ms | 50 ms | M2 |
| `ui_show_version`, ui.c:704-728 | sleeps 40 ms | 40 ms | M2 |
| `menu_brightness_acb` outer loop, ui.c:1441-1456 (H4) | spins | `IDLE_WAIT` | M2 |
| `menu_brightness_acb` step loop, ui.c:1444-1452 (H4) | sleeps 200 ms, then `btn_wait_release` | 200 ms, then as above | M2 |
| `ui_menu_lever`, ui.c:3091-3102 | sleeps 100 ms, then `btn_wait_release` | 100 ms, then as above; `menu::lever` | M0 |
| `ui_menu_touch`, ui.c:3112 and 3118 | `touch_wait_release` | as above; `menu::touch` | M0 |
| `ui_keypad_touch`, ui.c:3762 | `touch_wait_release` | as above | M1 |
| `ui_keypad_lever`, ui.c:3778-3787 | sleeps 100 ms, then `btn_wait_release` | 100 ms, then as above | M1 |
| `lever_move_marker`, ui.c:3816-3823 | `btn_wait_release` | as above | M2 |
| `lever_frequency`, ui.c:3865, 3871, 3875, 3879 | `btn_wait_release` until zero | as above | M2 |
| `lever_edelay`, ui.c:3897 | `btn_wait_release` until zero | as above | M2 |
| `touch_pickup_marker` drag, ui.c:3936-3944 | sleeps 50 ms when the marker stays; spins while it moves | 50 ms, or `IDLE_WAIT` | M2 |
| `touch_lever_mode_select`, ui.c:3956 | `touch_wait_release` | as above | M2 |
| `touch_made_screenshot`, ui.c:4012 | `touch_wait_release` | as above | M2 |
| `ui_normal_touch`, ui.c:4026 | `touch_wait_release` | as above | M2 |
| `browser_open_file` viewer loop, vna_browser.c:171-194 | spins: a CPU delay of 100 ms at :188, no thread sleep | 100 ms | M3 |
| `browser_open_file`, vna_browser.c:185 | `touch_wait_release` | as above | M3 |
| `ui_browser_touch`, vna_browser.c:334 | `touch_wait_release` | as above | M3 |
| `ui_browser_lever`, vna_browser.c:348-357 | sleeps 100 ms, then `btn_wait_release` | 100 ms, then as above | M3 |

`ui_message_box` with a time is also called at ui.c:856, 884, 2226 and 4063 and at vna_browser.c:166 and 223; these waits go through the same function. The disabled code at ui.c:324 and 4001 is not built.

Not service points: the ADC conversions of the touch sampling and every delay inside a driver.

Whether a wait reads console input is decided inside the wait function, not here: while a console command is stored or executing (`touchcal`, `touchtest`, `msg`) it reads nothing (DECISION.md section 1, invariant 1).

## Interfaces defined here

`Host` in `mod.rs` is the one port of the UI. Its methods are the narrowest ones the UI needs from modules that had not landed on this branch's base. The image adapts them.

| Methods | Stands for | Owner |
|---|---|---|
| `now`, `wait`, `requests`, `clear_requests` | `vna_core::sweep` service point and the operation requests | T06 |
| `ui_claim` | `shell_ui_claim`, main.c:257 | T03 (console) |
| `buttons`, `touch_mode`, `touch_drive`, `touch_sample`, `touch_watchdog` | `GpioPin`, `Adc`, `AdcWatchdog` of `vna-hal` A10 | T01 |
| `set_area_size`, `request_to_draw_cells_behind_menu` | `vna_core::plot` | T08b |
| `app`, `ui` | The image owns the application state and the UI state in one object, so a UI function takes one pointer | T08c |

Decisions that a reviewer should check:

- `ui_process` clears all operation requests at its end, as C does (ui.c:4076). A lever or touch edge that arrives during the pass is dropped, as in C.
- `touch_position` divides by the calibration span without a test in C (ui.c:609, 611). The Rust code gives the result of the firmware's libgcc for a zero divisor, so equal calibration corners do not panic.
- `1 << selection` with no selection (ui.c:3092, 3109) is zero on the target (Thumb shift by 255). The Rust code gives zero.

## Verification state

- `tests/t08c_menu.rs`: every item of every C menu table and the buttons that `menu_next_item` gives for each table, on both boards, read back from the C compiled for the host. Negative control: two reordered items of the top menu are reported.
- The lever and touch state machines are not yet compared with C. The scripted oracle (virtual clock, lever and touch events, display record) comes with M1.

## Symbols of ui.o

Sizes in bytes. `strings` is the string section of a function; `(file scope)` holds the strings and constants of tables.

| Symbol | Kind | H | H4 | Owner |
|---|---|---:|---:|---|
| `bmp_header_v4` | rodata | 122 | 122 | T09b |
| `cal_crc_warning` | rodata | 16 | 16 | T09b |
| `file_opt` | rodata | 112 | 112 | T09b |
| `load_bmp` | code | 120 | 132 | T09b |
| `load_cal` | code | 556 | 548 | T09b |
| `load_cal` | strings | 11 | 11 | T09b |
| `load_cmd` | code | 124 | 136 | T09b |
| `load_cmd` | strings | 9 | 9 | T09b |
| `load_snp` | code | 204 | 204 | T09b |
| `load_tiff` | code | 272 | 256 | T09b |
| `partial_import` | rodata | 18 | 18 | T09b |
| `s1_file_header` | rodata | 43 | 43 | T09b |
| `s1_file_param` | rodata | 13 | 13 | T09b |
| `s2_file_header` | rodata | 43 | 43 | T09b |
| `s2_file_param` | rodata | 29 | 29 | T09b |
| `save_bin` | code | 16 | 12 | T09b |
| `save_bmp` | code | 100 | 104 | T09b |
| `save_cal` | code | 52 | 52 | T09b |
| `save_snp` | code | 176 | 184 | T09b |
| `save_tiff` | code | 156 | 160 | T09b |
| `sd_close_file` | code | 36 | 36 | T09b |
| `sd_findnext` | code | 98 | 88 | T09b |
| `sd_read_full` | code | 30 | 28 | T09b |
| `sd_write_full` | code | 30 | 28 | T09b |
| `snp_parse_line` | code | 484 | 464 | T09b |
| `snp_parse_line` | strings | 3 | 3 | T09b |
| `snp_scaled_integer` | code | 128 | 112 | T09b |
| `snp_stream_file` | code | 292 | 300 | T09b |
| `tif_header` | rodata | 104 | 104 | T09b |
| `(file scope)` | rodata | 65 | 65 | UI |
| `(file scope)` | strings | 1813 | 1832 | UI |
| `apply_VNA_mode` | code | 112 | 108 | UI |
| `browser_btn` | rodata | 40 | 40 | UI |
| `browser_draw_button` | code | 144 | 162 | UI |
| `browser_draw_buttons` | code | 52 | 56 | UI |
| `browser_draw_buttons` | strings | 8 | 8 | UI |
| `browser_get_button_pos` | code | 88 | 72 | UI |
| `browser_get_max` | code | 56 | 56 | UI |
| `browser_mode` | bss | 2 | 2 | UI |
| `btn_check` | code | 88 | 84 | UI |
| `btn_wait_release` | code | 140 | 140 | UI |
| `button_icons` | rodata | 132 | 132 | UI |
| `c_list` | rodata | 10 | 10 | UI |
| `current_menu_get_count` | code | 64 | 40 | UI |
| `current_page` | bss | 2 | 2 | UI |
| `ensure_selection` | code | 64 | 64 | UI |
| `file_count` | bss | 2 | 2 | UI |
| `gen_names` | rodata | 12 | 12 | UI |
| `get_buttons` | code | 40 | 40 | UI |
| `getTouchPoint` | code | 84 | 88 | UI |
| `getTouchPoint` | strings | 11 | 11 | UI |
| `handle_button_interrupt` | code | 16 | 16 | UI |
| `handle_touch_interrupt` | code | 16 | 16 | UI |
| `input_amplitude` | code | 276 | 268 | UI |
| `input_amplitude` | strings | 20 | 20 | UI |
| `input_cable_len` | code | 84 | 84 | UI |
| `input_cable_len` | strings | 13 | 13 | UI |
| `input_date_time` | code | 264 | 276 | UI |
| `input_edelay` | code | 84 | 92 | UI |
| `input_edelay` | strings | 22 | 22 | UI |
| `input_filename` | code | 20 | 16 | UI |
| `input_freq` | code | 100 | 116 | UI |
| `input_freq` | strings | 19 | 19 | UI |
| `input_harmonic` | code | 52 | 48 | UI |
| `input_measure_r` | code | 28 | 28 | UI |
| `input_points` | code | 32 | 32 | UI |
| `input_ref` | code | 32 | 32 | UI |
| `input_rtc_cal` | code | 24 | 28 | UI |
| `input_s21_offset` | code | 32 | 32 | UI |
| `input_scale` | code | 32 | 32 | UI |
| `input_var_delay` | code | 68 | 68 | UI |
| `input_var_delay` | strings | 16 | 16 | UI |
| `input_vbat` | code | 28 | 24 | UI |
| `input_velocity` | code | 32 | 28 | UI |
| `input_xtal` | code | 28 | 28 | UI |
| `key_pos` | rodata | 16 | 16 | UI |
| `keyboard_get_float` | code | 16 | 12 | UI |
| `keyboard_get_freq` | code | 16 | 12 | UI |
| `keyboard_temp` | bss | 1 | 1 | UI |
| `keypad_click` | code | 576 | 568 | UI |
| `keypad_draw_button` | code | 152 | 160 | UI |
| `keypad_mode` | bss | 1 | 1 | UI |
| `keypad_type_list` | rodata | 32 | 32 | UI |
| `keypads` | bss | 4 | 4 | UI |
| `keypads_float` | rodata | 34 | 34 | UI |
| `keypads_freq` | rodata | 34 | 34 | UI |
| `keypads_mfloat` | rodata | 34 | 34 | UI |
| `keypads_mkufloat` | rodata | 34 | 34 | UI |
| `keypads_mode_tbl` | rodata | 330 | 330 | UI |
| `keypads_nfloat` | rodata | 34 | 34 | UI |
| `keypads_percent` | rodata | 34 | 34 | UI |
| `keypads_text` | rodata | 82 | 82 | UI |
| `keypads_ufloat` | rodata | 34 | 34 | UI |
| `kp_buf` | bss | 19 | 19 | UI |
| `last_button` | bss | 2 | 2 | UI |
| `last_button_down_ticks` | bss | 4 | 4 | UI |
| `last_button_repeat_ticks` | bss | 4 | 4 | UI |
| `last_touch_status` | bss | 1 | 1 | UI |
| `last_touch_x` | bss | 2 | 2 | UI |
| `last_touch_y` | bss | 2 | 2 | UI |
| `lcd_setBrightness` | code | 0 | 22 | UI |
| `menu_auto_scale_cb` | code | 448 | 396 | UI |
| `menu_back` | rodata | 20 | 20 | UI |
| `menu_back_cb` | code | 10 | 6 | UI |
| `menu_band_sel_acb` | code | 56 | 52 | UI |
| `menu_bandwidth` | rodata | 70 | 70 | UI |
| `menu_bandwidth_acb` | code | 40 | 36 | UI |
| `menu_bandwidth_sel_acb` | code | 36 | 32 | UI |
| `menu_brightness_acb` | code | 0 | 164 | UI |
| `menu_brightness_acb` | strings | 0 | 41 | UI |
| `menu_button_height` | data | 2 | 2 | UI |
| `menu_cal` | rodata | 80 | 80 | UI |
| `menu_cal_apply_acb` | code | 72 | 64 | UI |
| `menu_cal_enh_acb` | code | 40 | 32 | UI |
| `menu_cal_range_acb` | code | 108 | 124 | UI |
| `menu_cal_range_acb` | strings | 25 | 25 | UI |
| `menu_cal_reset_cb` | code | 40 | 32 | UI |
| `menu_caldone_cb` | code | 32 | 32 | UI |
| `menu_calop` | rodata | 80 | 80 | UI |
| `menu_calop_acb` | code | 60 | 64 | UI |
| `menu_channel_acb` | code | 88 | 84 | UI |
| `menu_channel_acb` | strings | 25 | 25 | UI |
| `menu_clear` | rodata | 20 | 20 | UI |
| `menu_config` | rodata | 80 | 90 | UI |
| `menu_config_cb` | code | 412 | 400 | UI |
| `menu_config_cb` | strings | 82 | 84 | UI |
| `menu_connection` | rodata | 30 | 30 | UI |
| `menu_current_level` | bss | 1 | 1 | UI |
| `menu_device` | rodata | 90 | 90 | UI |
| `menu_device1` | rodata | 70 | 70 | UI |
| `menu_dfu` | rodata | 20 | 20 | UI |
| `menu_dfu_cb` | code | 8 | 4 | UI |
| `menu_display` | rodata | 90 | 90 | UI |
| `menu_draw` | code | 464 | 372 | UI |
| `menu_draw` | strings | 82 | 84 | UI |
| `menu_format2` | rodata | 100 | 100 | UI |
| `menu_format3` | rodata | 80 | 80 | UI |
| `menu_format4` | rodata | 80 | 80 | UI |
| `menu_format_acb` | code | 212 | 212 | UI |
| `menu_format_acb` | strings | 8 | 8 | UI |
| `menu_formatS11` | rodata | 100 | 100 | UI |
| `menu_formatS21` | rodata | 100 | 100 | UI |
| `menu_invoke` | code | 188 | 120 | UI |
| `menu_keyboard_acb` | code | 72 | 48 | UI |
| `menu_marker` | rodata | 70 | 70 | UI |
| `menu_marker_delta_acb` | code | 40 | 32 | UI |
| `menu_marker_disable_all_cb` | code | 72 | 52 | UI |
| `menu_marker_op_cb` | code | 208 | 208 | UI |
| `menu_marker_ops` | rodata | 60 | 60 | UI |
| `menu_marker_s11smith` | rodata | 100 | 100 | UI |
| `menu_marker_s21smith` | rodata | 80 | 80 | UI |
| `menu_marker_search_dir_cb` | code | 48 | 48 | UI |
| `menu_marker_sel` | rodata | 110 | 110 | UI |
| `menu_marker_sel_acb` | code | 200 | 196 | UI |
| `menu_marker_smith_acb` | code | 76 | 72 | UI |
| `menu_marker_tracking_acb` | code | 28 | 28 | UI |
| `menu_measure` | rodata | 90 | 90 | UI |
| `menu_measure_acb` | code | 72 | 72 | UI |
| `menu_measure_cable` | rodata | 50 | 50 | UI |
| `menu_measure_cb` | code | 28 | 24 | UI |
| `menu_measure_filter` | rodata | 30 | 30 | UI |
| `menu_measure_lc` | rodata | 30 | 30 | UI |
| `menu_measure_list` | rodata | 32 | 32 | UI |
| `menu_measure_resonance` | rodata | 30 | 30 | UI |
| `menu_measure_s21` | rodata | 60 | 60 | UI |
| `menu_move_back` | code | 36 | 36 | UI |
| `menu_offset` | rodata | 90 | 90 | UI |
| `menu_offset_acb` | code | 44 | 36 | UI |
| `menu_offset_sel_acb` | code | 32 | 24 | UI |
| `menu_pause_acb` | code | 48 | 48 | UI |
| `menu_pause_acb` | strings | 13 | 13 | UI |
| `menu_points_acb` | code | 44 | 40 | UI |
| `menu_points_sel_acb` | code | 32 | 24 | UI |
| `menu_power` | rodata | 60 | 60 | UI |
| `menu_power_acb` | code | 40 | 36 | UI |
| `menu_power_sel_acb` | code | 52 | 48 | UI |
| `menu_power_sel_acb` | strings | 14 | 14 | UI |
| `menu_push_submenu` | code | 36 | 32 | UI |
| `menu_recall` | rodata | 70 | 90 | UI |
| `menu_recall_acb` | code | 40 | 40 | UI |
| `menu_rtc` | rodata | 50 | 50 | UI |
| `menu_rtc_out_acb` | code | 52 | 44 | UI |
| `menu_rtc_out_acb` | strings | 14 | 14 | UI |
| `menu_save` | rodata | 70 | 90 | UI |
| `menu_save_acb` | code | 64 | 64 | UI |
| `menu_save_acb` | strings | 18 | 18 | UI |
| `menu_scale` | rodata | 100 | 100 | UI |
| `menu_scale_keyboard_acb` | code | 72 | 84 | UI |
| `menu_sdcard` | rodata | 80 | 80 | UI |
| `menu_sdcard_browse` | rodata | 50 | 50 | UI |
| `menu_sdcard_browse_cb` | code | 28 | 24 | UI |
| `menu_sdcard_cb` | code | 72 | 80 | UI |
| `menu_serial_speed` | rodata | 110 | 110 | UI |
| `menu_serial_speed_acb` | code | 44 | 40 | UI |
| `menu_serial_speed_sel_acb` | code | 32 | 24 | UI |
| `menu_smooth_acb` | code | 36 | 34 | UI |
| `menu_smooth_count` | rodata | 80 | 80 | UI |
| `menu_stack` | data | 20 | 20 | UI |
| `menu_stimulus` | rodata | 90 | 90 | UI |
| `menu_stored_trace_acb` | code | 40 | 44 | UI |
| `menu_stored_trace_acb` | strings | 12 | 12 | UI |
| `menu_sweep_points` | rodata | 40 | 70 | UI |
| `menu_top` | rodata | 100 | 100 | UI |
| `menu_trace` | rodata | 60 | 60 | UI |
| `menu_trace_acb` | code | 96 | 96 | UI |
| `menu_traces_acb` | code | 40 | 36 | UI |
| `menu_transform` | rodata | 70 | 70 | UI |
| `menu_transform_acb` | code | 56 | 60 | UI |
| `menu_transform_filter_acb` | code | 40 | 36 | UI |
| `menu_transform_window_acb` | code | 80 | 80 | UI |
| `menu_transform_window_acb` | strings | 23 | 23 | UI |
| `menu_vna_mode_acb` | code | 88 | 64 | UI |
| `operation_requested` | bss | 1 | 1 | UI |
| `page_count` | bss | 2 | 2 | UI |
| `period_pos` | code | 24 | 24 | UI |
| `point_counts_set` | rodata | 4 | 10 | UI |
| `remote_touch_set` | code | 80 | 116 | UI |
| `save_retry_notice` | bss | 1 | 1 | UI |
| `select_lever_mode` | code | 32 | 32 | UI |
| `selection` | data | 1 | 1 | UI |
| `step_round` | code | 60 | 60 | UI |
| `touch_bitmap` | rodata | 18 | 18 | UI |
| `touch_check` | code | 244 | 260 | UI |
| `touch_position` | code | 156 | 140 | UI |
| `touch_prepare_sense` | code | 64 | 68 | UI |
| `touch_remote` | bss | 1 | 1 | UI |
| `touch_start_watchdog` | code | 48 | 56 | UI |
| `touch_status_flag` | bss | 1 | 1 | UI |
| `touch_stop_watchdog` | code | 28 | 24 | UI |
| `touch_wait_release` | code | 12 | 12 | UI |
| `ui_browser_lever` | code | 124 | 120 | UI |
| `ui_browser_touch` | code | 124 | 124 | UI |
| `ui_draw_button` | code | 164 | 180 | UI |
| `ui_enter_dfu` | code | 40 | 40 | UI |
| `ui_enter_dfu` | strings | 81 | 81 | UI |
| `ui_handler` | rodata | 32 | 32 | UI |
| `ui_init` | code | 60 | 64 | UI |
| `ui_keypad_lever` | code | 160 | 148 | UI |
| `ui_keypad_touch` | code | 140 | 148 | UI |
| `ui_menu_lever` | code | 112 | 120 | UI |
| `ui_menu_touch` | code | 84 | 88 | UI |
| `ui_message_box` | code | 192 | 192 | UI |
| `ui_mode` | bss | 1 | 1 | UI |
| `ui_mode_browser` | code | 80 | 84 | UI |
| `ui_mode_keypad` | code | 200 | 188 | UI |
| `ui_mode_menu` | code | 36 | 40 | UI |
| `ui_mode_normal` | code | 60 | 56 | UI |
| `ui_normal_lever` | code | 568 | 512 | UI |
| `ui_normal_touch` | code | 388 | 400 | UI |
| `ui_process` | code | 208 | 204 | UI |
| `ui_process` | strings | 12 | 12 | UI |
| `ui_set_slot_label` | code | 68 | 84 | UI |
| `ui_set_slot_label` | strings | 14 | 14 | UI |
| `ui_touch_cal_exec` | code | 68 | 72 | UI |
| `ui_touch_cal_exec` | strings | 23 | 23 | UI |
| `ui_touch_draw_test` | code | 128 | 128 | UI |
| `ui_touch_draw_test` | strings | 56 | 56 | UI |
| `units` | rodata | 16 | 16 | UI |
| `usart_speed` | rodata | 40 | 40 | UI |
| `vna_mode_data` | rodata | 66 | 66 | UI |
| `browser_draw_page` | code | 296 | 304 | shared |
| `browser_draw_page` | strings | 26 | 26 | shared |
| `browser_key_press` | code | 840 | 828 | shared |
| `browser_key_press` | strings | 96 | 96 | shared |
| `ui_save_file` | code | 328 | 352 | shared |
| `ui_save_file` | strings | 61 | 70 | shared |
