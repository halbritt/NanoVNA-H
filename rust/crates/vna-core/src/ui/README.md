# User interface (task T08c)

Rust port of `ui.c` and of the UI half of `vna_modules/vna_browser.c`. C locators name the baseline `cb6427c`.

Status: milestone M3 complete. The menu tree, the menu engine, the lever and touch state machines, the dispatch of `ui_process`, the menu drawing, the message box, the keypad, all menu and keypad callbacks, the lever and the touch panel over the plot, the touch calibration, touch test, version, DFU and brightness screens, the file browser, and the SD card save flow are ported and compared with `ui.c` and `vna_modules/vna_browser.c` event by event on both boards.

| File | Content | C |
|---|---|---|
| `mod.rs` | `Host`, `Ui`, `Board`, `process`, `mode_normal`, the four functions for the console | ui.c:51-190, 4058 |
| `input.rs` | Lever and touch state machines, remote touch | ui.c:245-520, 596 |
| `menu_data.rs` | The menu tree: `ITEMS`, `LABELS`, callback numbers | ui.c:2290-2880 |
| `menu.rs` | Menu engine: stack, selection, lever, touch, invoke | ui.c:2900-3120 |
| `draw.rs` | Button, message box, menu drawing, the button icons | ui.c:522-575, 2975-3060, icons_menu.c:74 |
| `keypad.rs` | Keypad tables, drawing, entry, the 17 input callbacks | ui.c:3130-3790 |
| `callbacks.rs` | The 49 menu callbacks and `apply_vna_mode` | ui.c:740-2290 |
| `normal.rs` | The lever and the touch panel over the plot | ui.c:3811-4028 |
| `screens.rs` | Touch calibration and test, version, DFU, brightness, the touch mark | ui.c:574-643, 683-740, 1426-1460, icons_menu.c:28-41 |
| `browser.rs` | File browser UI, picture viewer loop, retry notices, save flow | vna_browser.c, ui.c:2170-2256, 4060-4068 |
| `oracle.c` | ui.c and vna_browser.c for the host: table dump and event record | |

## Size split of ui.o

`ui.o` holds `ui.c`, `icons_menu.c` and `vna_browser.c`. The table at the end of this file lists every input section of `ui.o` in the two baseline images, with its owner. Reproduce it with `tests/t08c_size/split.py` (it reads `H.map` and `H4.map` of the pinned C build under `~/.cache/build/nanovna-rust-port/t03-cb6427c`). A size is the room that the section takes in the linked image: the map gives each input section its size in the object, and the script counts it up to the address of the next map entry, as BASELINE.md does.

| Owner | H flash | H4 flash | Content |
|---|---:|---:|---|
| UI, replaced through M3 | 17,417 | 17,379 | Everything of T08c that no other task shares, minus "UI elsewhere" |
| UI, another owner in the port | 92 | 96 | Rows marked "UI elsewhere". `handle_button_interrupt` and `handle_touch_interrupt` (32 B): the request flags are behind `Host::requests` (T06). `ui_init` (60 B and 64 B): the start-up of the image, see "Interfaces defined here" |
| UI | 17,509 | 17,475 | Everything of T08c that no other task shares |
| shared | 1,647 | 1,676 | `ui_save_file`, `browser_key_press`, `browser_draw_page` with their strings |
| T09b | 3,413 | 3,383 | File formats, loaders and savers, `file_opt`, `sd_findnext`, `sd_close_file` |
| ui.o | 22,569 | 22,534 | |

Static RAM of `ui.o`: 77 B on both boards (`kp_buf` is 19 B on both).

Three corrections to earlier tables:

- Linked sizes. Three string sections of `ui.o` take no room in the image, because the linker found each of their strings in an earlier section: those of `menu_channel_acb` (25 B), `menu_draw` (82 B on H, 84 B on H4) and `menu_rtc_out_acb` (14 B). The table of M1 at `13907eb` counted them at their size in the object. That made the C figures 121 B (H) and 123 B (H4) too high: `ui.o` 22,690 and 22,657, UI 17,630 and 17,598, the replaced part 14,783 and 14,564, and the margin of the port 256 B and 135 B. BASELINE.md has `ui.o` without the button icons: 22,437 and 22,402, which is this table less 132 B.

- `units` (16 B, the frequency units of the SnP header parser, ui.c:1602) is T09b's. M0 counted it for the UI, so the UI row was 17,646 and 17,614.
- At M0 the object sizes were 132 B above the `ui.o` row of BASELINE.md on both boards (22,690 and 22,657 against 22,558 and 22,525). The cause is `button_icons` (icons_menu.c, 132 B on both boards: six 11x11 icons of 22 B), which ui.c includes and which is an input section of `ui.o`. The port holds the icons in the UI too (`draw::ICONS`), so they are on both sides of the comparison below.

The three shared functions each hold code of both tasks:

- `ui_save_file` (ui.c:2170; 328 B and 61 B of strings on H). T09b names, creates, writes and closes the file. The UI owns the measurement claim, the console claim, the sweep pause, the redraw before a screenshot and the message box.
- `browser_key_press` (vna_browser.c:268; 840 B and 96 B of strings on H) contains `browser_open_file` and `browser_run_file_io`. T09b selects, deletes and loads the file (`files::browser`). The UI owns the keys, the claims, the message box and the viewer loop.
- `browser_draw_page` (vna_browser.c:215; 296 B and 26 B of strings on H). T09b reads the directory page. The UI draws the buttons, the page line and the NO CARD box.

The split inside these functions is not measured. With about half of each on either side, the UI base is about 18,330 B on H; the limits are 17,509 B and 19,156 B.

## Size of the ported part (M0 to M3)

`tests/t08c_size/measure` builds a probe for each board with the release profile of the workspace. The probe exports what other C modules call in `ui.o` (`ui_process`, `apply_VNA_mode`, `touch_position`, `remote_touch_set`, `ui_message_box`, `ui_touch_cal_exec`, `ui_touch_draw_test`, `ui_enter_dfu` and, on the H4, `lcd_setBrightness`), and every `Host` method is an external call. Where `mod.rs` has a function for the console, the export calls that function. Run on 2026-12-08 on master `3a3a696`, flash bytes:

| Area | C, H | Rust, H | C, H4 | Rust, H4 |
|---|---:|---:|---:|---:|
| Buttons and touch | 900 | 854 | 940 | 798 |
| Process, modes, menu and keypad engine | 2,000 | 3,924 | 1,888 | 3,912 |
| Drawing | 972 | 1,374 | 904 | 1,378 |
| Menu callbacks | 3,497 | 4,496 | 3,299 | 4,658 |
| Keypad callbacks | 1,318 | 1,460 | 1,330 | 1,384 |
| Lever and touch over the plot, screens | 2,009 | 872 | 2,186 | 1,000 |
| Browser and save | 2,443 | 1,746 | 2,478 | 1,810 |
| Tables, texts and initial data | 5,925 | 4,321 | 6,030 | 4,362 |
| Probe only: `Host` methods and shared code | 0 | 78 | 0 | 176 |
| Total | 19,064 | 19,125 | 19,055 | 19,478 |

The C column includes the three `shared` functions (`ui_save_file`, `browser_draw_page`, `browser_key_press`: 1,647 B on H, 1,676 B on H4) inside "Browser and save"; those functions also hold file-half code (naming, FatFs calls) that lives in T09b on the Rust side. Against C `UI + shared` (19,064 B on H, 19,055 B on H4), the Rust probe is 61 B above on the H and 423 B (2.2 %) above on the H4. Against C `UI` alone without `shared` (17,417 B on H, 17,379 B on H4), the Rust probe is 1,708 B above on the H and 2,099 B above on the H4; with half of `shared` attributed to the UI (about 18,240 B on H), the probe is about 885 B above. From M2 (`16,676 B` / `16,991 B`) to M3 (`19,125 B` / `19,478 B`), the Rust probe grew by 2,449 B on the H and 2,487 B on the H4 (`browser.rs` 1,746 B / 1,810 B — including +74 B / +42 B for the R51 full-width ordinal guard, `page_drawn` tracking, and failed-mount release order, and +28 B / +24 B for clamping `count - first` at `-key::FILE` — plus `browser::retry_notices`/`touch`/`lever` inline in `ui_process`, `browser::mode_browser` inline in `callbacks::call`, and browser/save texts). The `dt >= 500 ms` rule in `input::btn_wait_step` (see the decisions) is 4 B above M2 on the H and 18 B above M2 on the H4. The limit of the message box delay (review R34) is 12 B of the Rust figure on both boards.

The areas and not the functions are compared: with link-time optimization a Rust function holds every function that it alone calls. `callbacks::call` (4,056 B on H, 4,176 B on H4) holds all 49 menu callbacks, `browser::mode_browser` and, on the H4, the brightness screen. `keypad::callback` (1,460 B on H, 1,384 B on H4) is the 17 input callbacks and `ui_keyboard_cb`. The exported `ui_process` (2,244 B on H, 2,192 B on H4) holds the lever and touch handlers of the menu, keypad, plot and browser plus `browser::retry_notices`: all of `normal.rs` except `step_round` and all of `browser::{touch, lever, retry_notices}` are in it. So the areas of engine, plot, callbacks and browser are read together. The texts of the screens and browser are in "Tables, texts and initial data" on the Rust side and with their functions on the C side. `measure --symbols` lists the sections of the probe; `split.py` lists the C symbols and gives each its area.

Where the two sides differ:

- Tables. A C menu item is 10 B: type, data, a label pointer and a function pointer. `ITEMS` has one word an item (302 items, 1,208 B) with the label as an offset into `LABELS` (1,647 B) and the callback as a number. A C keypad mode is 10 B and a row of `MODES` is 4 B, with the names in `NAMES`.
- Engine and drawing. The code that reads the packed tables is here: the fields of an item word, the label by offset, the name of a keypad mode by count, and the argument type of a label, which C reads from a union.
- Menu callbacks. C reaches a callback through the pointer in its item. `callbacks::call` selects by the callback number. The setters of `AppState` that have one caller are inline in it; C calls them in `main.o`.
- Lever and touch over the plot. `ui_normal_lever` and `ui_normal_touch` are 956 B on the H; the export `ui_process` grew from 800 B to 1,824 B with `normal.rs`. Each `Host` call passes the image pointer, which C does not have. `set_active_trace` and the read of the electrical delay are inline here and calls into `main.o` in C. A marker or a trace is read through a tested index.
- Screens. A formatted print takes its arguments as an array of `Arg` (12 B an argument, built on the stack); C pushes words.
- H4. The same source is nearer to the C on the H than on the H4. From M1 to M2 the area of the engine grew by 1,078 B on the H and by 1,146 B on the H4, for 956 B and 912 B of `ui_normal_lever` and `ui_normal_touch`. The brightness screen, which only the H4 links, is about 247 B (about 162 B inside `callbacks::call`, 84 B in `set_brightness`, `print_brightness` and the export) for 186 B of C code. No source change that was tried closed this. The H4 image has 51,484 B of room and the H image 1,900 B (BASELINE.md).

Functions that are out of line on purpose, each with the saving that the probe of the H showed: `screens::show_version` (40 B, and its arguments stay out of the frame of `callbacks::call`), `draw::Button::new` (40 B), `keypad::current` (36 B), `menu::item_at` (20 B), `menu::selection_bit` (12 B), `keypad::draw_numeric_input` (8 B), `callbacks::select_lever_mode` (4 B). Other functions were tried and were smaller inline.

Not in the Rust column: the setters of `vna_core::app` that stay functions of their own in the probe (1,070 B on H, 920 B on H4: `update_frequencies`, `set_sweep_frequency`, `set_marker_index`, `set_sweep_points`, `set_trace_scale`, `set_trace_refpos`, `set_trace_channel`, `set_electrical_delay`, `restore_sweep_grid`, `toggle_sweep`). Their C counterparts are in `main.o`.

Panic and formatter: the probe object has no symbol of `core::panicking` or `core::fmt`; `measure` fails if it has one.

Runtime helpers that the probe object needs, next to those of the C `ui.o`:

| Board | Rust probe | C `ui.o` |
|---|---|---|
| H | `__aeabi_f2iz`, `fadd`, `fsub`, `fmul`, `fdiv`, `fcmpeq`, `fcmpge`, `fcmpgt`, `fcmplt`, `fcmpun`, `i2f`, `ui2f`, `idiv`, `uidiv`, `uidivmod`, `lmul`, `memclr4`, `memcpy` | `__aeabi_f2d`, `f2iz`, `fadd`, `fsub`, `fmul`, `fdiv`, `fcmpeq`, `fcmpge`, `fcmpgt`, `fcmplt`, `i2f`, `ui2f`, `idiv`, `idivmod`, `uidiv`, `uidivmod`, `lasr`, `__gnu_thumb1_case_shi`, `_uhi`, `_uqi`, `memcpy`, `memset` |
| H4 | `__aeabi_memclr4`, `__aeabi_memcpy` | `__aeabi_f2d`, `memcpy`, `memset` |

- `__aeabi_fcmpun` is the test for a number that is not a number, which the C build leaves out under `-ffast-math`. The C image has the helper for `plot.o`.
- `__aeabi_lmul` is called only in `set_sweep_frequency` of `vna_core::app`. The C image has it for `main.o`.
- `__aeabi_memclr4` clears the label of a `Button`; C calls `memset`.
- M2 and M3 add no helper on either board.
- C needs `__aeabi_f2d` because a float argument of its formatter becomes a double. The port gives the formatter an `f32`.

Static RAM: the UI has no static of its own, and the probe object has no `.data` and no `.bss` section. `Ui` is 60 B (asserted in `mod.rs`; +8 B over M2 for `file_flags`, `page_drawn` in alignment padding, `file_count` and `page`, where C has 9 B for `browser_mode`, `file_count`, `page_count`, `current_page` and `save_retry_notice`) and is a field of the state object of the image. The C statics of `ui.o` are 77 B (75 B excluding `operation_requested` which is T06's).

### Statics above 64 bytes

All are read-only data in flash, the same on both boards.

| Table | Bytes | Content | C |
|---|---:|---|---|
| `menu_data::LABELS` | 1,647 | The menu labels, each ended by a zero byte | The label strings of the menu tables |
| `menu_data::ITEMS` | 1,208 | 302 menu items of one word | `menu_top` to `menu_measure_resonance`, 10 B an item |
| `keypad::NAMES` | 234 | The names of the keypad modes | The name strings of `keypads_mode_tbl` |
| `keypad::MODES` | 132 | 33 keypad modes of one word | `keypads_mode_tbl`, 330 B |
| `draw::ICONS` | 132 | Six 11x11 button icons | `button_icons`, 132 B |
| The text of `screens::enter_dfu` | 80 | The two lines of the DFU screen | The same string of `ui_enter_dfu`, 81 B |
| `keypad::TAILS` | 70 | The last five keys of the seven numeric layouts | `keypads_freq` to `keypads_percent`, 34 B each |

The other read-only sections of the probe are 64 B or smaller: 67 sections and 818 B on the H, 69 sections and 859 B on the H4. `screens::TOUCH_BITMAP`, the mark of the touch calibration, is 18 B (`touch_bitmap`, icons_menu.c:32).

### Stack

`tests/t08c_size/stack.py` reads the frames and the calls of the probe object; `measure` prints its result. A call out of the object (a `Host` method) is not followed: that stack is the called module's. The object has no recursion and no call through a function pointer; its 24 calls through a register go to addresses from the literal pool of the caller.

| Function | H frame | H4 frame |
|---|---:|---:|
| `ui_process` (the export, with `ui::process`) | 88 | 72 |
| `menu::invoke` | 24 | 16 |
| `menu::draw` | 160 | 144 |
| `callbacks::call` | 96 | 112 |
| `callbacks::keyboard` | 16 | 16 |
| `keypad::callback` | 112 | 136 |
| `browser::save_file` | 80 | 80 |
| `draw::message_box` | 88 | 88 |
| `draw::button` | 64 | 72 |
| Deepest chain | 728 | 736 |

At M2 the deepest chain was 592 B and 564 B and ended in `AppState::set_marker_index`. With M3, `keypad::callback` calls `browser::save_file` (80 B, including the 33-byte filename buffer) which calls `draw::message_box` and `draw::button`, and `ui_process` grew by 32 B (H) and 24 B (H4) with `browser::touch` inline. The version screen is out of line, so the seven arguments of its clock line (84 B) are in its own frame and not in that of `callbacks::call`.

The number is an upper limit from the call graph (`stack.py` counts pushes, pre-indexed SP stores such as `str.w r8, [sp, #-4]!` on H4, and SP subtractions). The script does not know the arguments: `menu::draw` calls a callback only to fill a button, and with a button `callbacks::keyboard` reads the value and never calls `browser::save_file`, so this chain does not occur as a whole. Within the probe alone (excluding host/driver frames), the deepest reachable browser path is `ui_process -> browser::key_press -> draw_page -> draw_buttons -> draw_button -> draw::button` (488 B on H, 464 B on H4) and the deepest reachable save path is named save through `keypad::click -> keypad::callback -> browser::save_file -> draw::message_box -> draw::button` (488 B on H, 504 B on H4).

## Wait list

Every loop of the C UI that waits for input or for time. "Sleeps" is a thread sleep in C, during which its console thread runs. "Spins" is a loop without a sleep, which relies on the higher priority of the console thread. In Rust each pass calls `Host::wait`, the one service point; a pass in which C spins waits `IDLE_WAIT` (1 ms).

| C loop | C | Rust wait per pass | Milestone |
|---|---|---|---|
| `btn_check` debounce, ui.c:262-267 | sleeps 2 ms | 2 ms, `input::btn_check` | M0 |
| `btn_wait_release`, ui.c:286-320 | sleeps 10 ms | 10 ms, `input::btn_wait_step` (every C caller is a step loop; ends a loop at the first click event with the push stored whose `dt`, counted from the lever sample that began the loop, is 500 ms or more; see the decisions) | M0 |
| `touch_wait_release`, ui.c:517-520 | spins | `IDLE_WAIT`, `input::touch_wait_release` | M0 |
| `ui_message_box`, ui.c:570-572 | sleeps `delay` once, or 50 ms a pass until a click or a touch | the same times, `draw::message_box` | M1 |
| `getTouchPoint`, ui.c:582 | `touch_wait_release` | as above; `screens::touch_point` | M2 |
| `ui_touch_draw_test` outer loop, ui.c:630-643 | spins | `IDLE_WAIT`, `screens::touch_draw_test` | M2 |
| `ui_touch_draw_test` drag loop, ui.c:634-641 | sleeps 50 ms | 50 ms | M2 |
| `ui_show_version`, ui.c:704-728 | sleeps 40 ms | 40 ms, `screens::show_version` | M2 |
| `menu_brightness_acb` outer loop, ui.c:1441-1456 (H4) | spins | `IDLE_WAIT`, `screens::brightness` | M2 |
| `menu_brightness_acb` step loop, ui.c:1444-1452 (H4) | sleeps 200 ms, then `btn_wait_release`, until its result is zero | 200 ms, then as above (`input::btn_wait_step`); `screens::brightness` | M2 |
| `ui_menu_lever`, ui.c:3091-3102 | sleeps 100 ms, then `btn_wait_release` | 100 ms, then as above; `menu::lever` | M0 |
| `ui_menu_touch`, ui.c:3112 and 3118 | `touch_wait_release` | as above; `menu::touch` | M0 |
| `ui_keypad_touch`, ui.c:3762 | `touch_wait_release` | as above; `keypad::touch` | M1 |
| `ui_keypad_lever`, ui.c:3778-3787 | sleeps 100 ms, then `btn_wait_release` | 100 ms, then as above; `keypad::lever` | M1 |
| `lever_move_marker`, ui.c:3816-3823 | `btn_wait_release` | as above; `normal::lever_move_marker` | M2 |
| `lever_frequency`, ui.c:3865, 3871, 3875, 3879 | `btn_wait_release` until zero | as above, once: `normal::lever_frequency` releases the lever and then sets the frequency | M2 |
| `lever_edelay`, ui.c:3897 | `btn_wait_release` until zero | as above; `normal::lever_edelay` | M2 |
| `touch_pickup_marker` drag, ui.c:3936-3944 | sleeps 50 ms when the marker stays; spins while it moves | 50 ms, or `IDLE_WAIT`; `normal::touch_pickup_marker` | M2 |
| `touch_lever_mode_select`, ui.c:3956 | `touch_wait_release` | as above | M2 |
| `touch_made_screenshot`, ui.c:4012 | `touch_wait_release` | as above | M2 |
| `ui_normal_touch`, ui.c:4026 | `touch_wait_release` | as above | M2 |
| `browser_open_file` viewer loop, vna_browser.c:171-194 | spins: a CPU delay of 100 ms at :188, no thread sleep | 100 ms, `browser::open_file` | M3 |
| `browser_open_file`, vna_browser.c:185 | `touch_wait_release` | as above; `browser::open_file` | M3 |
| `ui_browser_touch`, vna_browser.c:334 | `touch_wait_release` | as above; `browser::touch` | M3 |
| `ui_browser_lever`, vna_browser.c:348-357 | sleeps 100 ms, then `btn_wait_release` | 100 ms, then as above (`input::btn_wait_step`); `browser::lever` | M3 |

`ui_message_box` with a time is also called at ui.c:856, 884, 2226 and 4063 and at vna_browser.c:166 and 223; these waits go through the same function. The disabled code at ui.c:324 and 4001 is not built.

These loops last as long as the input lasts, as in C: the release loops end when the lever or the panel is released, and the box without a time ends at a click or a touch. With both lever directions down at once the selection of a menu does not move and `ui_menu_lever` repeats until the release (ui.c:3091-3103); the port does the same and adds no limit. No loop of the port allocates: `vna-core` has no heap.

Not service points: the ADC conversions of the touch sampling and every delay inside a driver.

Whether a wait reads console input is decided inside the wait function, not here: while a console command is stored or executing (`touchcal`, `touchtest`, `msg`) it reads nothing (DECISION.md section 1, invariant 1).

## Interfaces defined here

`Host` in `mod.rs` is the one port of the UI: one implementation per image, static dispatch. Every call from ui.c into another module is one method. Where the owning module is on master the method names its function; where it is not, the method is the narrowest one the UI needs and the image adapts it.

| Methods | Stands for | Owner |
|---|---|---|
| `app`, `app_plot`, `ui` | The image owns the application state, the plot hooks and the UI state in one object, so a UI function takes one pointer | T08c |
| `now`, `wait`, `requests`, `clear_requests` | `vna_core::sweep` service point and the operation requests | T06 |
| `cal_collect` | `cal_collect`, main.c: one calibration standard, with its sweep | T06 |
| `ui_claim`, `update_serial_speed`, `reset_console` | `shell_ui_claim` (main.c:257), `shell_update_speed`, `shell_reset_console` | T03 |
| `buttons`, `touch_mode`, `touch_drive`, `touch_sample`, `touch_watchdog` | `GpioPin::is_high`, `GpioPin::configure` with `vna_hal::PinMode`, `GpioPin::set_high`, `Adc::sample`, `AdcWatchdog::set_touch_watchdog` of `vna-hal` | T01 |
| `system_reset`, `rtc_output`, `toggle_rtc_output`, `rtc_bcd`, `set_rtc_bcd`, `rtc_trim`, `set_rtc_trim` | `SystemControl::reset`, `RtcControl` of `vna-hal`, and the BCD registers | T01 |
| `lcd_colors`, `lcd_background`, `lcd_fill`, `lcd_text`, `lcd_font`, `lcd_bitmap`, `lcd_digit`, `lcd_char_size`, `lcd_text_size`, `lcd_set_flip` | `gfx::Screen` and the LCD driver. The image owns the digit bitmaps (the 16x22 numeric font, `numfont16x22.c`) | E7 |
| `format` | `fmt::format_buf` (`plot_printf`) with the decimal sign of `VNA_MODE_SEPARATOR`. `ui::Arg` is `fmt::Arg` | T07 |
| `parse_float`, `parse_uint` | `my_atof`, `my_atoui`, common.c | T03 |
| `set_area_size`, `request_to_draw_cells_behind_menu`, `redraw_after_flip`, `trace_type_name`, `smith_format_name`, `trace_symbol`, `trace_value`, `group_delay`, `marker_search`, `marker_search_dir`, `stored_traces`, `toggle_stored_trace` | `vna_core::plot` | T08b |
| `set_measure_mode`, `cable_length`, `set_cable_length` | `vna_core::measure` | T08d |
| `cal_done`, `cal_eterm_defaults`, `load_properties`, `save_slot`, `save_config`, `clear_config_and_slots`, `slot_range`, `last_save_slot`, `detach_save_slot` | Calibration solve and the stored settings | T05 |
| `synth_power`, `set_frequency_offset`, `set_band_mode`, `set_tcxo` | The si5351 driver | T02 |
| `lcd_print`, `lcd_clear`, `lcd_line` | `lcd_printf` (the formatter of T07, then the text), `lcd_clear_screen`, `lcd_line` | E7 |
| `distance_to_index`, `search_nearest_index`, `redraw_marker` | `vna_core::plot` (plot.c:1051, 1058, 1641) | T08b |
| `backlight`, `enter_dfu`, `battery_millivolts`, `rtc_binary`, `rtc_on_crystal` | `dac_setvalue_ch2` (`Dac::write`, H4 only), `boardDFUEnter` (`SystemControl::enter_dfu`), `adc_vbat_read`, `rtc_get_dr_bin` with `rtc_get_tr_bin`, and the clock source bits of `RCC->BDCR` | T01 |
| `info_line` | `info_about`, main.c:160: the lines of the version screen | T13 |
| `ui_release_sd` | `shell_ui_release_sd`, main.c:276: release `UI_BUSY` and run any deferred display-flip redraw | T03 / T13 |
| `draw_all` | `draw_all`, plot.c:1779: draw now before a screenshot captures the display buffer | T08b |
| `browser_page`, `browser_file`, `save_file` | `vna_core::files` (T09b): directory walk (capped at `u16::MAX` = 65,535 per `compat-browser-count-cap`), delete/load (returning `BrowserFile::{MountFailed, None, Loaded(FileLoaded)}` so failed mounts keep C's release order, and setting colours 1 on 0 after finding the file and before opening it, vna_browser.c:117), and file save (`FileSaved`, `FILE_NAME_BYTES = 33`) | T09b |

The setters of `AppState` (T06, on master) are called directly, with the plot hooks of `app_plot`.

For the console, `mod.rs` keeps the four functions that the image's `UiControl` forwards to (five of the nine methods of `UiControl` are not UI functions, so the image implements `UiControl` and forwards these four):

| Function | Console command | Does |
|---|---|---|
| `ui::touch_calibration` | `touchcal`, main.c:2583 | `ui_touch_cal_exec`, then gives the four calibration words that the command prints. The command requests the redraw of the screen |
| `ui::touch_test` | `touchtest`, main.c:2595 | `ui_touch_draw_test`. Nothing is redrawn afterwards, as in C |
| `ui::message` | `msg`, main.c:3129 | `ui_message_box`, with the arguments in the order of the command: delay, text, header |
| `ui::remote_touch` | `touch` and `release`, main.c:3036-3049 | `remote_touch_set`. It returns `op::TOUCH` and the caller raises that request, as C calls `handle_touch_interrupt`: the request flags are the sweep service's (T06) |

Start-up of the image. `ui_init` (ui.c:4141) starts the ADC, the lever interrupts, the 10 ms timer and the touch watchdog, which are drivers of the image. Its UI part is two calls, in this order: `input::touch_prepare_sense` and `input::touch_start_watchdog`. The H4 image then sets the stored backlight with `screens::set_brightness` (main.c:3640).

The panel lines take the pin modes of `vna-hal` in the order of C. C sets the level of a line and then makes it an output (ui.c:363-366, 386-391), so `touch_drive` comes before `touch_mode` with `OutputHigh` or `OutputLow`, and the mode names the level that the line already has. `PinMode` has the same variants on master and at the HAL pin 851471c. The methods of `GpioPin` can fail on master; the `Host` methods return nothing, so the image decides what a failure of a line does.

Decisions that a reviewer should check:

- `ui_process` clears all operation requests at its end, as C does (ui.c:4076). A lever or touch edge that arrives during the pass is dropped, as in C.
- `touch_position` divides by the calibration span without a test in C (ui.c:609, 611), so equal calibration corners divide by zero. Both images give zero then, for every dividend, and the Rust code gives zero and does not panic: pixel 16 on each axis, mirrored on a flipped display. H calls `__divsi3` of libgcc, whose path for a zero divisor loads zero and returns through `__aeabi_idiv0` (`H.elf`, 0x080004da to 0x080004e2). H4 has the `sdiv` instruction (`H4.elf`, 0x0800d9da and 0x0800d9f8) with the divide trap off. Review R34b ran both images in an emulator for this; the first fix of R34 had the H saturate, which only the ARM-state code of libgcc does.
- `1 << selection` with no selection (ui.c:3092, 3109) is zero on the target (Thumb shift by 255). The Rust code gives zero.
- A timed message box waits `delay` milliseconds. The firmware multiplies the delay by 100,000 in 32 bits (`MS2ST`, ui.c:571; `H.elf`, 0x0800fd6a), so from 42,950 ms on the product wraps and C waits another, shorter time. The port waits the given time up to 42,949,672 ms, the most that the tick counter holds, and that long for a larger delay. Only the console command `msg` gives a delay of its own (main.c:3135); the delays of the UI are 2,000 ms.
- A menu label is a formatter pattern with at most one argument, which C takes from a union (`b->p1`). The port reads the conversion of the label and gives the formatter the argument of that type (`draw::label_argument`): `%d` signed, `%s` text, `%F` and `%f` float (the union bits), any other unsigned.
- `apply_vna_mode` with a bit beyond the 11 rows of `vna_mode_data` reads past the table in C (ui.c:1090). The port changes bit 11 to 15 as C does and requests the backup redraw only; a bit from 16 on changes nothing, as in C. The menu data and the name list of the console command give 0 to 10.
- `menu_marker_search_dir_cb` without an active marker reads `markers[-1].index` in C; the search then returns at once. The port passes 0.
- `Host::system_reset` returns nothing so that a host can implement it; on the target it does not return. The code after it is what C has after `NVIC_SystemReset`.
- `Host::rtc_bcd` gives the registers as `rtc_get_dr_bcd` and `rtc_get_tr_bcd` do, without the weekday and the reserved bits (hardware.h:107).
- The float arithmetic of the callbacks and of the keypad has the order of the C source and single-precision constants (the firmware is built with `-fsingle-precision-constant`). It does not follow what `-ffast-math` permits the firmware compiler; see "Limits of the comparison".
- The two `memmove` of the sign key (ui.c:3684, 3688) are byte loops, and a row of `keypad::MODES` is one aligned word. A slice copy brings a panic path, and an unaligned row brings `__aeabi_uread4` on Cortex-M0.

Decisions of M2:

- Every step loop over the lever — including the H4 brightness item (`screens::brightness`, ui.c:1437-1460) and the browser (`browser::lever`, vna_modules/vna_browser.c:348-357) — calls `input::btn_wait_step` (lead, 2026-12-08; COMPAT `compat-lever-rule-long-tick`). This is the one place where the UI leaves ui.c on purpose: the port equals C wherever C ends, and ends a loop that C never ends at the first click event whose `dt`, counted from the lever sample that began the loop (`btn_check`, ui.c:272), is 500 ms or more. `btn_wait_release` (ui.c:285-320) reads every 10 ms inside the same call while the contacts equal the stored state (`changed == 0`), and once after each pass (`100 + 10 ms` in menu, keypad and browser; `200 + 10 ms` in brightness; `10 ms` in the plot loops). It gives `EVT_BUTTON_DOWN_LONG` when `dt >= 500 ms` with the push down and `EVT_BUTTON_SINGLE_CLICK` when the push differs from the stored lever state, storing nothing in either case (ui.c:297-300). No caller acts on either event, so with the push in the stored state, C can return zero and leave the loop at any read with `dt < 500 ms` that finds the push down, kept or pressed again, and a direction changed (including pressing the same contacts again to re-enter the 10 ms read loop and changing a direction before 500 ms). The first chance after a release read is one pass later (110 ms in the menu, keypad and browser; 210 ms in the brightness item) or the next 10 ms read in the plot loops. Once `dt >= 500 ms`, every read gives either `DOWN_LONG` (push down) or `CLICK` (push released), stores nothing, and the step loop never ends: the menu (ui.c:3091-3102), the keypad (ui.c:3778-3787), the marker lever (ui.c:3816-3823), the waits of the frequency lever (ui.c:3865-3879) and of the delay lever (ui.c:3897), the brightness item (ui.c:1444-1452), and the browser (vna_modules/vna_browser.c:348-357). The UI then takes no lever and no touch input until a reset; each pass waits in the service point, so the rest of the firmware runs. The stored state gets the push in two ways: a lever sample with the push and a direction both new in a handler that takes only the push alone as a click (the keypad at ui.c:3772, the browser at vna_browser.c:343, and the brightness item), or a direction that comes while the push of an earlier click is still down (every loop; the lever interrupt is on the rising edge only, ui.c:4103-4105). In the port, `btn_wait_step` gives zero for the click event when the stored lever state has the push and that call's `dt`, counted from the lever sample that began the loop, is at least `DOWN_LONG_TICKS` (500 ms). The stored lever state and `button_down_ticks` stay as `btn_check` left them, as after any click. Every path that ends in C matches C line for line to its end in `step_loops_end_at_the_release_of_the_push` and `screens_match_c`: direction released or changed with the push kept down, way-out after release before 500 ms (including re-entering the 10 ms read loop mid-pass), the menu way-out at 455 ms (pass 4, `dt = 430 ms`), the brightness way-out at pass 2 (~410 ms) and via a 10 ms read (~440 ms), and a push while a direction is held (which leaves no push in the stored state). Where C never ends — the release without a way-out, a long push with the push stored, releasing the push while a direction stays down after 500 ms, or a menu way-out from 465 ms (`dt = 540 ms`) — the port stays in the loop while the push is down (`DOWN_LONG` does not end it), leaves the step loop at the first click event whose `dt` is 500 ms or more even while a direction remains down, and leaves `button_down_ticks` unchanged so an immediate `btn_check` emits zero 2 ms debounce waits (returning to the outer loop in the brightness item, where a later step or click works normally). In C, the menu, keypad, marker lever and brightness scripts without a way-out, and the menu 465 ms case, never end (the oracle stops each at its limit of 200,000 waits).
- `touch_pickup_marker` keeps the least distance and the number of its trace and marker in one word. That needs a distance that is not negative, which `Host::distance_to_index` states: it is the squared distance of plot.c:1051. A marker at an equal distance later in the order of C does not replace the first one, as in C. The sum of plot.c:1055 leaves the range of `int` only for a point 32,768 pixels from the marker on both axes, which the console's `touch` can name; C has no defined result there.
- The plot position of a touch is computed in the widths of C. C subtracts `OFFSETX` in `int` (ui.c:3901, 3938). The pickup gives the result to `distance_to_index`, whose parameters are `int16_t` (nanovna.h:1123), so it wraps there: `touch -32768 61` on the console is 32,758 pixels right of the plot origin on the H. The drag gives it to `search_nearest_index` as `int` (plot.c:1058), so `Host::search_nearest_index` takes two `i32`. The stand-ins of the oracle have the parameter types of the two C functions.
- During a drag the console can switch the active marker off (`marker off`, main.c:2550). C then reads `markers[-1].index` (ui.c:3939). The port takes the index as changed; `AppState::set_marker_index` ignores the marker, and the pass waits `IDLE_WAIT`. The same while the lever moves the marker: C reads `markers[-1].index` on its next pass (ui.c:3817), and the port steps from point 0 for the marker that is not there, which changes nothing. Both loops ask the host to redraw marker -1, which plot.c:1642 ignores.
- `lever_edelay` multiplies by one of two constants, `1.0 + STEP_RATIO` and `1.0 - STEP_RATIO`, where C computes `1.0f + ratio` and `1.0f - ratio` with a ratio of 0.2 or -0.2 (ui.c:3889-3891): the same two values. The sign bit of the delay selects them. It differs from the C test `value > 0` only for a zero and for a value that is not a number, and for those both products are the same.
- `lever_edelay` takes the channel of the current trace, and channel 0 without one, as C does (ui.c:3886). For a channel above 1 C reads and writes past the two delays; the port reads the delay of `channel & 1`, and `set_electrical_delay` ignores the channel.
- `touch_cal_exec` reads the flip setting once, before the first touch, as C does (ui.c:594): a console command that flips the display during the screen does not change where the second corner is stored.
- The two texts of the touch calibration are whole (`TOUCH UPPER LEFT *`, `TOUCH LOWER RIGHT *`); C formats the corner into `"TOUCH %s *"` (ui.c:580). The same characters are drawn at the same place.
- The version screen takes the date and the time as `Host::rtc_binary` gives them, 0x00YYMMDD and 0x00HHMMSS with binary fields, the time register first (ui.c:713-714). C gives the three time macros the date word (ui.c:719-721), and the macros read the variable `tr` whatever their argument is (hardware.h:99-101), so C prints the time word; the port takes the time word. The battery voltage is widened without its sign, as in C (ui.c:725).
- `cb::BRIGHTNESS_ACB` calls the screen only where `Board::h4` is set. The item is in the menu of the H4 only, so the H image does not link the screen.

Decisions of M3:

- Full-width ordinal validation in `browser::open_file` (R51 high finding, R51b LOW-1a, R51c LOW-1, vna_browser.c:103-110, 140-148): after deleting the sole file of the last page at `first = 65,520`, `page` stays beyond `page_count`; on H (20 files per page) empty slots `16..19` have ordinals `65,536..65,539` (which C wraps to `0..3`), and on H4 (30 files per page) empty slots `16..29` have ordinals `65,536..65,549` (which C wraps to `0..13`). Rust checks `selected < 0 || selected >= files` at full `i32` width before narrowing `selected as u16`, treating those slots as empty (in DEL mode it leaves DEL and redraws; in normal mode it closes the browser). C's `(uint16_t)sel >= file_count` wraps those ordinals (`0..3` on H, `0..13` on H4), passes the guard, claims SD (and for imports, the measurement reservation), mounts, and walks all 65,520 directory entries in `browser_run_file_io(int sel)` before finding nothing; if a console command holds the measurement (`direct = 1`), C sets `BROWSER_IMPORT_RETRY` (keeping the browser open with DEL still set and showing `"Busy. Retry"` once the console releases). Verified on both boards (`browser_matches_c`: exact unlink trace without touching `F0000.s1p`, plus the busy-console DEL and normal-mode stale-page behavior).
- Directory count above 65,535 (`compat-browser-count-cap`, lead decision, R51, R51b LOW-1b, R51c NIT-1): the adapter gives the UI `min(count, 65_535)` (`u16::MAX`) and delivers only files at ordinals `< 65_535`; from there the UI behaves as C does with 65,535 files (`3,277` pages on H, `2,185` on H4). Ordinals from 65,535 up are never shown, including when the card grows past 65,535 while the browser is open (`file_count` already known at 65,535, card now 65,540: C paints `F65535..F65539` as unselectable slots on its last page, whereas Rust erases those slots). This is a deliberate difference from C, whose `uint16_t file_count` wraps (`vna_browser.c:20,248-251`: at 65,536 files C wraps `file_count` to 0 and prints `- 1 | 0 -`; at 65,537 files C wraps to 1 and prints `- 1 | 1 -` while still painting a full page). In addition, `draw_file` records the page's actual drawn count in `Ui::page_drawn`: when at least one file was painted (`page_drawn > 0`), `draw_page` erases only slots `page_drawn..files_per_page`, so painted buttons are never erased even if an adapter wraps `count`; when no file was painted (`page_drawn == 0`), the erase starts at `clamp(count - first, -4, 0)`. Verified at 65,535 (full C match in `browser_matches_c`), 65,536, 65,537, and card growth 65,535 -> 65,540 on both boards (`inputs_without_a_defined_c_result`).
- `browser_draw_page` when `count < first` (vna_browser.c:253-259, `browser_get_button_pos` :50): triggered when the card changes externally between the initial file count and a page turn or recount (a UI delete always leaves `count >= first`). C computes `cnt = count - first` (negative) and loops `browser_get_button_pos(cnt + FILE_BUTTON_FILE, &btn)` with `FILE_BUTTON_FILE = 4`:
  - At `1 <= first - count <= 4` (`count - first` in `-4..=-1`): C is defined — `cnt + 4` indexes `browser_btn[0..=3]`, issuing `lcd_fill` over those bottom button rectangles before the file slots and the footer fill that covers them. Rust clamps `place` at `-key::FILE` (`-4`) when `page_drawn == 0` and equals pinned C line for line on both boards (`browser_matches_c`).
  - At `first - count >= 5` (`count - first <= -5`): C reads before `browser_btn[]` (undefined). Rust stays clamped at `-key::FILE` (`-4`, index `0`), filling `browser_btn[0..=3]` and all `files_per_page` file slots in order without out-of-bounds access (exact ordered fill sequence verified at `-5` and `-17`/`-27` in `inputs_without_a_defined_c_result`).
  - Deleting the sole file of the last page (`count == first`, e.g. 20 on H, 30 on H4, or 65,520) is a separate, defined empty-page case where `cnt - start_file == 0` on both sides and both C and Rust match line for line.
- `browser_draw_page` background ordering: C sets `lcd_set_background(LCD_MENU_COLOR)` after opening the directory and before the first file button is drawn (vna_browser.c:230). Because `Host::browser_page` may invoke its `file` callback either during or after the directory walk, `draw_file` sets the background before place 0, and `draw_page` sets it when `page_drawn == 0` (no file on the page).
- `Host::browser_file` colour contract: C calls `lcd_set_colors(LCD_FG_COLOR, LCD_BG_COLOR)` (1 on 0) after finding the file and before opening it (vna_browser.c:117), which loaders that draw and the subsequent `lcd_clear_screen()` on a loader error rely on. `Host::browser_file` owns that call at the same point.
- `browser_open_file` failed-mount release order (vna_browser.c:151-160, R51): on a failed `f_mount`, C releases the SD claim (`shell_ui_release_sd`, which may run a deferred flip redraw in `main.c:276-283`) while `measurement_io_active` is still 1 (gating console commands in `main.c:3482`), and clears `end_measurement_io()` afterwards; on all other outcomes (including a failed `f_open`), C clears `end_measurement_io()` before releasing SD (`measurement_io_active == 0`). `Host::browser_file` returns `BrowserFile::MountFailed` vs `BrowserFile::None` / `BrowserFile::Loaded` so the port preserves C's exact release order on every path; both the oracle and the Rust test host record `release_sd <io>` and `end_io` so the order of `ui_release_sd` and `end_measurement_io` is compared line for line in `browser::open_file`, `browser::save_file` and `browser::retry_notices`.
- `browser_open_file` viewer loop (vna_browser.c:187-188, nanovna.h:376; lead decision `compat-viewer-wait`): C comments out `chThdSleepMilliseconds(100)` with `"Device hang after ~2min in this place, not switch thread back"` (`vna_browser.c:187`) and spins in `delayMilliseconds(100)` (`_delay_8t`, the only `delayMilliseconds` call in the baseline outside ChibiOS) without yielding. The port keeps `Host::wait(100 * TICKS_PER_MS)` so console commands and remote touch remain serviced while viewing a picture, accepting the risk that whether C's ~2-minute hang returns depends on the image's `wait` implementation (the host oracle maps `delayMilliseconds(100)` to `host_sleep(100)` and cannot observe that hang). Integration hardware gate: BMP and TIFF viewer idle for at least 10 minutes, with and without console traffic.
- `ui_browser_lever` (vna_browser.c:342-357): calls `input::btn_wait_step` (`compat-lever-rule-long-tick`, same `dt >= 500 ms` rule as all other step loops). Its exact-click predicate (`status == EVT_BUTTON_SINGLE_CLICK`, vna_browser.c:343) allows a direction+push sample in one read to enter the step loop with `PUSH` stored, in addition to a direction while an earlier click's push is held; the `dt >= 500 ms` cutoff applies at the first click event generated on push release.
- `FILE_NAME_BYTES = 33` (`FF_LFN_BUF + 1`, matching H4 `FILINFO.fname` with its terminating zero; a saved filename is at most 31 bytes). `FileSaved::Name(u8)` and `FileLoaded.name: u8` carry byte lengths; `Ui` stores `file_flags`, `page_drawn` (in padding), `file_count` and `page` (+8 B over M2 to 60 B total; `page_count` is computed from `file_count`).
- `save_file` leaves reading `Ui::keypad_buffer()` to `Host::save_file` when `named` is true.

## Verification state

Run each command under the host rule of the campaign, from `rust/`: `systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- env CARGO_BUILD_JOBS=3 <command>`.

- `cargo test --locked -p vna-core --test t08c_menu` (3 tests): every item of every C menu table, the buttons that `menu_next_item` gives for each table, the 33 keypad modes with their names, the eight key layouts, the two key grids, the font of each board, the 132 bytes of the button icons, the ten constants of the plot area that the handlers of `normal.rs` and `screens.rs` use (with the board name), the touch mark with its 18 bytes, and `FILES_PER_PAGE` plus every browser button rectangle (`browser_get_button_pos`), read back from the C compiled for the host. Negative controls: two reordered items of the top menu, and two swapped keys of each layout, are reported.
- `cargo test --locked -p vna-core --test t08c_events` (16 tests; two of them, `inputs_without_a_defined_c_result` and `message_box_delay_is_limited_to_the_tick_counter`, do not run C: they hold the results of the decisions above for which C has no defined result or deliberately differs, on both boards: equal touch calibration corners, a mode bit beyond the table, a marker search and a menu step without a selection, the markers switched off while the lever moves one or the touch drags one, the electrical delay of a trace on a channel above 1, a browser page drawn when `count - first <= -5` (exact ordered erase fills at `-5` and `-17`/`-27`), directory counts `65,535 / 65,536 / 65,537` under `compat-browser-count-cap` plus `page_drawn` erase preservation under wrapped counts, and the message box delay): scripts of lever, touch and set-up events run against `ui.c` and `vna_modules/vna_browser.c` compiled for the host and against this module. Each side prints every display call, every wait, every call into another module (including `release_sd <io>` with the measurement reservation flag and `end_io` for `end_measurement_io`) and, after each event, the UI and application state (mode, menu level and name, selection, keypad state, touch state, browser/SD state `fc/pg/ff/io/dr`, and the fields of `AppState` that a callback can change). The two records must be equal line for line, for both boards.
- `crates/vna-core/tests/t08c_size/measure`: the size, helper and stack evidence above.

| Test of `t08c_events` | Covers |
|---|---|
| `every_menu_item_matches_c` | Each button of each of the 42 menus drawn and clicked, from five application states (default; paused sweep with an interpolated calibration; SWR on S21 with two markers; Smith formats without a marker; a nano-unit trace) |
| `every_trace_type_matches_c` | Each of the 30 trace types on each channel, and the Smith chart with each of its 13 marker formats: every button of the ten menus whose items depend on the trace |
| `every_measure_and_band_mode_matches_c` | Each of the 8 measurement modes with the 3 band modes: every button of the menus that hold an item which depends on them |
| `keypad_matches_c` | Each of the 33 keypad modes: nine entries by touch, each ended by each key of the layout that ends an entry, for two trace types; backspace on an empty entry; a touch beside the keys; the lever with steps, held repeat and click; the text keypad with a full name, corrections, cancel and confirm |
| `menu_lever_matches_c` | Steps, held repeat, leaving the menu at either end, both directions, a long push, and all of it with the display flipped |
| `menu_touch_matches_c` | Panel and console touches on each button row of three menus and beside the menu, normal and flipped; the console claim |
| `message_box_and_modes_match_c` | The message box with a time, without a text, ended by click, by panel touch and by console touch; each of the 11 mode bits cleared, set and toggled; single-button redraws |
| `normal_lever_matches_c` | The lever over the plot. The marker: steps, the held repeat up to and against each end, another active marker, none, one that is off, the display flipped. The two frequencies in both sweep notations: every branch of the 1-2-5 step, each decade, every limit, a held lever. The electrical delay with and without a jog step, on each channel. The click, and the lever modes without a handler |
| `step_loops_end_at_the_release_of_the_push` | The `dt >= 500 ms` rule in `btn_wait_step`, for the menu, the keypad (push+direction in one sample, and direction while click push is down), the marker lever, the frequency lever, the delay lever, and the file browser (push+direction in one sample, and direction while click push is down). For each: plain step, way-out after release before 500 ms, push kept down with direction released or changed before 500 ms, mid-pass 10 ms read way-out after release, and push while direction held, each compared with C to its end; port-only scripts for short release without a way-out, long push (700 ms) with the push stored, releasing the push while a direction stays down after 500 ms, and an immediate next `btn_check` confirming `button_down_ticks` is unchanged at the exit, pinning step fields, `lb` (stored lever contacts) and exact `sleep 10` / `sleep 2` counts. Menu boundary cases at 455 ms (with C to its end) and 465 ms (port alone, ends on release after `DOWN_LONG`), and push+direction in one sample in the menu (with C) |
| `normal_touch_matches_c` | The touch panel over the plot. A marker picked up and dragged by the console and by the panel, normal and flipped: along its trace, away from it, held; the nearest of several, two at the same distance, the pickup distance as a strict limit, no marker; the extremes of the console's `touch` on each axis, as a tap and during a drag. The screenshot area and its limits. The lever mode by touch and the keypad at the second touch, frequency and time domain, with a delay and without. The menu anywhere else, also while a console command waits |
| `screens_match_c` | The touch calibration by the panel, normal and flipped, and by the console; the touch test with lines by panel and console and the click that ends it; the version screen with clock and battery until a click, a panel touch or a console touch; on the H4 the backlight at start-up and the brightness item with steps, a held lever to each end, both directions at once and the click; then the `btn_wait_step` paths: way-out at pass 2 (~410 ms), push kept down with direction released or changed, mid-pass 10 ms read way-out (~440 ms), and push while direction held with C to their end, and port-only short release (also pinning zero debounce waits in the outer `btn_check` after exit), long push (1500 ms), and push released at 1500 ms while up stays down until 2500 ms, each leaving the step loop at `dt >= 500 ms` and closing on a later click. The H menu has no brightness item |
| `browser_matches_c` | File browser across all five browse formats and six file counts (0 to two full pages + 1), lever wrap and repeat, touch grid and empty slots on page 2, partly-full page 2 (`per_page + 8`: lever down from `-1`, lever up from last file, touch on first empty slot), `count - first` in `-4..=-1`, every loader/close/restore/open outcome for Touchstone/CAL/CMD, BMP and TIFF picture viewer navigation by lever and touch (edges of thirds, error box 100 ms), delete mode (including deleting the last file of page 2 leaving `- 2 | 1 -` and closing on empty click), missing card during delete/load/page-turn, failed-mount (`release_sd 1` then `end_io`) vs failed-open (`end_io` then `release_sd 0`) release boundary, 65,535-file full match, stale last page at 65,521 files (exact unlink trace on both boards verifying `F0000.s1p` is not unlinked), and import retry notice while a console command holds measurement I/O |
| `save_file_matches_c` | SD card save flow across all five save formats: automatic names (BMP and TIFF, sweep running and paused, every mount/open/save/close/capture outcome), named saves via the text keypad (write, write fail, missing channel, time-domain restore, busy console retry, empty-name cancel), console busy save retry notice (including opening the browser before the console finishes so `SAVE_RETRY` survives `mode_browser` and displays once), and normal-mode touch screenshot with a card present (BMP/TIFF, auto and named) |
| `script_constants_match_the_port` | The numbers that the scripts use are those of the port |

One run compares 523 scripts on the H and 528 on the H4 in full: 50 of `step_loops_end_at_the_release_of_the_push` (six for each of its eight loops plus the menu 455 ms way-out and menu push+direction; it also runs 33 port-only scripts per board), 210 of `every_menu_item_matches_c` (42 menus from five states), 84 of `every_trace_type_matches_c`, 64 of `every_measure_and_band_mode_matches_c`, 33 of `keypad_matches_c`, 61 of `browser_matches_c` (plus the 65,521-file stale-page unlink trace comparison), 7 of `save_file_matches_c`, one each of the menu lever, menu touch and message box tests, three of `normal_lever_matches_c`, two of `normal_touch_matches_c` and six of `screens_match_c` (+5 brightness scripts with C to their end and +3 port-only on the H4).

How the comparison is built:

- The port follows ui.c everywhere that C ends; the one place it leaves ui.c on purpose is a step loop that C never ends (`compat-lever-rule-long-tick`, first decision of M2); each test says which port-only scripts have no end in C.
- Both sides stop at the same boundary. A call from ui.c into a module that `Host` stands for is replaced in the oracle by a macro and a recording stand-in; the Rust test host has the same stand-in. The setters of `AppState` and the C functions of main.c that they port run for real on both sides, and the state lines compare their effect.
- The formatter stand-in prints a conversion as its specification and the raw argument (`{.6F:4974240a}`), so the record shows the pattern and the argument the UI gives. The Rust stand-in also gives each pattern with its arguments to `vna_core::fmt` and fails if the formatter refuses them. What the formatter prints is T07's check.
- A bitmap is recorded with its bytes, so the icon that each button gets is compared as data.
- The number parser stand-in records the text of the entry and reads its decimal prefix.
- A pass of the spin loop of `touch_wait_release` is recorded as a 1 ms wait on both sides: the oracle wraps `touch_check` and adds the wait to each pass after the first.
- Time is virtual and moves only in the waits. An input change is scheduled for a time and applied by the wait that reaches it.
- Each scenario lists the calls it must reach (`assert_reached`), so a script that stops reaching a call fails.
- All C comes from the directory that `rust/checks/c-baseline` prints.

Negative controls: a lever that is not swapped under a flipped display is found at the first step after the flip; a release loop without one service wait is found at that line (lever and touch). For M2, a record without one wait is found at that line in each of three loops: the marker drag after a pass that moved the marker, the outer loop of the touch test, and the outer loop of the brightness item (H4). For M3, a record without one wait is found at that line in the picture viewer loop (`sleep 100`, `vna_browser.c:188`) and in `ui_browser_touch` (`sleep 1`, `vna_browser.c:334`). For the changes of review R40, eight mutants of the source were run by hand and each failed its test: the pickup with its old subtraction in 16 bits (`normal_touch_matches_c` stops at the overflow check); no repair of the brightness loop, and a repair on every click event (`screens_match_c`); a drag that narrows the point before the call, and a pickup that clamps where C wraps (`normal_touch_matches_c`, at the rows of the extremes); a lever that moves marker 0 when none is active, a drag that takes the point as old when none is active, and a delay written to `channel & 1` (`inputs_without_a_defined_c_result`). For the `dt >= 500 ms` rule in `btn_wait_step` (reviews R41 and `compat-lever-rule-long-tick`), ten mutants were run by hand and each failed: each caller of `btn_wait_step` with `btn_wait_release` in its place, and a helper that ends a loop on every click event; returning zero on `DOWN_LONG` too (`F072 menu long: waits`, 41 vs 43); storing the lever state on release (`F072 menu: lb`, `"0"` vs `"3"`); strict `held > DOWN_LONG_TICKS` (`F072 marker lever: short waits`, 52 vs 51); and omitting the `held >= DOWN_LONG_TICKS` check (`F303 brightness way out` and `F072 menu way out` against C); plus for R47 LOW-2, exiting only when every contact is released (`buttons == 0`: `F303` brightness `9` vs `5`, `F072 menu dir kept: waits` `48` vs `43`) and restarting `button_down_ticks = ticks` at the exit (`F303` outer `btn_check` `["sleep 1", "sleep 2"]` vs `["sleep 1", "sleep 1"]`, `F072 menu after exit: no debounce waits` `28` vs `22`).

Limits that make a wrong script fail and not grow (the first version of the scripts held an input for ever, and the two records grew until the kernel ended the test): more than 200,000 waits in one script fail on both sides (`WAITS`; the oracle exits with status 3); the Rust record fails above 2,000,000 lines (`RECORD_LINES`); the C record is read up to 256 MiB and the oracle is killed above that (`RECORD_BYTES`); the tests that run C take one lock (`ONE_AT_A_TIME`), so one C process runs at a time. These limits are in the test harness only.

A manual check on 2026-12-08, not part of the repository: 15 single-line changes of the port, one at a time, each run through both tests. The first 14 changed the order of the calibration steps, the harmonic limit, the days of a month, the text line of the message box, the long-press time, the touch threshold, the spin wait, three trace type masks, the offset step, the scale of the k, M and G keys, two keys of a layout and the round-grid mask. The tests found 11. The three that they did not find were type masks (`S11_AND_S21_TYPE_MASK`, `NANO_TYPE_MASK`, `SMITH_FORMATS`): no script had every trace type as the current trace. `every_trace_type_matches_c` and `every_measure_and_band_mode_matches_c` were added for that, and they find these three and a changed row of `MEASURE_MENUS`.

### Limits of the comparison

- The oracle is built with `-funsigned-char -fshort-enums -fsingle-precision-constant -ffp-contract=off`, which are the types and constants of the firmware build. With and without `-fshort-enums` the table dump and the records of all scripts were equal (checked on 2026-12-08). It is not built with `-ffast-math`: what that permits differs between the host compiler and the firmware compiler. Where the firmware compiler reorders a float expression of ui.c, the target result can differ from this record in the last bit; that comparison belongs on the target.
- One function of main.c is replaced in the oracle for that reason: `update_marker_index` (main.c:1700). The firmware evaluates `(points - 1) * (1 / span) * (f - start) + 0.5`, `AppState` follows it (T06), and a host build of the source gives another index where the value falls on a half: the default marker 1 goes to point 10 and not 9 when 101 points become 51.
- The FatFs calls, file loaders and savers are stand-ins on both sides (`oracle.c` replaces `f_mount`, `f_opendir`, `f_readdir`, `f_closedir`, `f_open`, `f_close`, `f_unlink` and the loaders/savers with a scripted card; the Rust test host implements `Host::{browser_page, browser_file, save_file}` with the same script). Actual FatFs I/O and file formats are T09a/T09b's check.
- The plot is a stand-in on both sides: the distance to a marker and the nearest point of a trace come from fixed marker places of the test hosts. What the plot answers on the device is T08b's check.
- The version lines, the clock, the clock source and the battery voltage are values of the test hosts; the script sets each of the four clock sources, a negative battery reading and a date and time with fields above their range.
- The display is compared as calls with their arguments. Pixels are the display task's check.
- The size probe measures the UI without an image. The final numbers are those of the linked images, when the `Host` of each image exists.

## Symbols of ui.o

Every loadable and RAM input section of `ui.o` in `H.map` and `H4.map` (output of `tests/t08c_size/split.py`). Sizes are bytes in the linked image; 0 means that the board does not have the symbol, or that the linker found all strings of the section in an earlier one.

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
| `units` | rodata | 16 | 16 | T09b |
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
| `handle_button_interrupt` | code | 16 | 16 | UI elsewhere |
| `handle_touch_interrupt` | code | 16 | 16 | UI elsewhere |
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
| `menu_channel_acb` | strings | 0 | 0 | UI |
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
| `menu_draw` | strings | 0 | 0 | UI |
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
| `menu_rtc_out_acb` | strings | 0 | 0 | UI |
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
| `operation_requested` | bss | 1 | 1 | UI elsewhere |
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
| `ui_init` | code | 60 | 64 | UI elsewhere |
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
| `usart_speed` | rodata | 40 | 40 | UI |
| `vna_mode_data` | rodata | 66 | 66 | UI |
| `browser_draw_page` | code | 296 | 304 | shared |
| `browser_draw_page` | strings | 26 | 26 | shared |
| `browser_key_press` | code | 840 | 828 | shared |
| `browser_key_press` | strings | 96 | 96 | shared |
| `ui_save_file` | code | 328 | 352 | shared |
| `ui_save_file` | strings | 61 | 70 | shared |
