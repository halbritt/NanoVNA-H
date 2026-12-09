# Feature verification matrix

The feature IDs match [INVENTORY.md](INVENTORY.md) at C baseline `cb6427c9c20002ebe26efd55808e50daee837bce`. Each evidence cell describes Rust verification for one target. The C builds and host runs in [BASELINE.md](BASELINE.md) are comparison inputs. Hardware availability and qualification status live in [INDEX.md](INDEX.md).

- **Host test** means a test of portable behavior or an independent C/captured fixture comparison.
- **Build or emulation** means a target-specific build assertion or a test of code from the target image. Record which ran when filling a cell.
- **Simulation** means an end-to-end host instrument scenario with modeled devices and controlled scheduling.
- **Hardware** means a result measured on the named physical board.

For each verified cell, record the candidate and evidence reference (`HASH PATH::TEST`). An unavailable board leaves hardware verification pending. `IMPLEMENTED, NOT VERIFIED` means the Rust code is on `master`, but no test compares its behavior for that target against the pinned C oracle or contract yet. `NOT APPLICABLE` means the capability is absent in that target's baseline configuration.

## Console

| Feature ID | H host test | H build or emulation | H simulation | H hardware | H4 host test | H4 build or emulation | H4 simulation | H4 hardware | Applicability reason |
|---|---|---|---|---|---|---|---|---|---|
| CMD-scan | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-scan_bin | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-data | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-frequencies | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-freq | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-sweep | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-power | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-offset | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-bandwidth | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-time | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-sd_list | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-sd_read | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-sd_delete | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-dac | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-saveconfig | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-clearconfig | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-dump | eeedb6d rust/crates/vna-core/tests/t07_console.rs::dump_replies_and_lanes_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | eeedb6d rust/crates/vna-core/tests/t07_console.rs::dump_replies_and_lanes_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-port | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-stat | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-gain | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-sample | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-test | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-touchcal | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-touchtest | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-pause | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-resume | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-msg | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-cal | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-save | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-recall | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-trace | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-marker | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-edelay | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-s21offset | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-capture | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-measure | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-refresh | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-touch | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-release | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-vbat | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-tcxo | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-reset | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-smooth | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-config | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-usart_cfg | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-usart | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-vbat_offset | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-transform | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-threshold | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-help | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-info | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-version | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-color | eeedb6d rust/crates/vna-core/tests/t07_console.rs::command_replies_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| CMD-i2c | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-si | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-lcd | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-threads | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-t | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-i | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |
| CMD-b | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Command's compile-time guard is disabled in both builds. |

## Front panel and acquisition

| Feature ID | H host test | H build or emulation | H simulation | H hardware | H4 host test | H4 build or emulation | H4 simulation | H4 hardware | Applicability reason |
|---|---|---|---|---|---|---|---|---|---|
| UI-NAV | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-LEVER | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-TOUCH | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-REMOTE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-KEYPAD | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-TRACE | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_random_states<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_redraw_sequence_and_small_sweeps<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::defaults_match<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::names_match | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_random_states<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_redraw_sequence_and_small_sweeps<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::defaults_match | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-S11FMT | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_random_states<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::defaults_match<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::names_match | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_random_states<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::defaults_match | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-S21FMT | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_random_states<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::defaults_match<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::names_match | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_random_states<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::defaults_match | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-MARKERS | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_random_states | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_random_states | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-SMITH | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h_random_states<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::names_match | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_every_trace_type<br>cd51207 rust/crates/vna-core/tests/t08b_frames.rs::h4_random_states | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-STIMULUS | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-BW | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-TIME | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-CAL | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-SLOTS | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-MEASURE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| MEAS-LC | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware<br>45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::channels_of_each_mode_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| MEAS-CABLE | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware<br>45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::channels_of_each_mode_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| MEAS-RESONANCE | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware<br>45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::channels_of_each_mode_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| MEAS-SHUNT | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware<br>45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::channels_of_each_mode_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| MEAS-SERIES | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware<br>45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::channels_of_each_mode_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | IMPLEMENTED, NOT VERIFIED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| MEAS-XTAL | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware<br>45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::channels_of_each_mode_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| MEAS-FILTER | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware<br>45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::channels_of_each_mode_match_c | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | 45dbef0 rust/crates/vna-core/tests/t08d_measure.rs::matches_the_c_firmware | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-CONFIG | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-EXPERT | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| UI-BRIGHT | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | Brightness control is H4-only. |
| UI-RENORM | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | Z renormalization is disabled in both builds. |
| ACQ-SWEEP | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| ACQ-RANGE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| ACQ-DSP | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |

## SD and shared workspace

| Feature ID | H host test | H build or emulation | H simulation | H hardware | H4 host test | H4 build or emulation | H4 simulation | H4 hardware | Applicability reason |
|---|---|---|---|---|---|---|---|---|---|
| SD-S1P-SAVE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-S2P-SAVE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-S1P-LOAD | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-S2P-LOAD | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-BMP-SAVE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-BMP-LOAD | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-TIFF | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-CAL-SAVE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-CAL-LOAD | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-BROWSER | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-NAMES | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-SCRIPTS | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-FW-DUMP | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-RECOVERY | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-FAT | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-EXFAT | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | H uses 8.3 names and excludes exFAT. |
| SD-SPI | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| SD-ARENA | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |

## Persistent formats

| Feature ID | H host test | H build or emulation | H simulation | H hardware | H4 host test | H4 build or emulation | H4 simulation | H4 hardware | Applicability reason |
|---|---|---|---|---|---|---|---|---|---|
| P-CONFIG | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| P-PROPS | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| P-SLOTS | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| P-SLOTS-EXT | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | H has only slots 0–4. |
| P-CHECKSUM | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| P-RTC | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| P-CAL | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |

## USB, clocks and board hardware

| Feature ID | H host test | H build or emulation | H simulation | H hardware | H4 host test | H4 build or emulation | H4 simulation | H4 hardware | Applicability reason |
|---|---|---|---|---|---|---|---|---|---|
| BRD-MCU | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-CLOCK | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-GPIO | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-SPI | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-I2C | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-I2S | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-TOUCH | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-LCD-H | a73b511 rust/crates/vna-drivers/tests/t08a_lcd_oracle.rs::ili9341_matches_c_oracle<br>a73b511 rust/crates/vna-drivers/tests/t08a_lcd_oracle.rs::st7789v_and_p3_match_c_oracle<br>a73b511 rust/crates/vna-drivers/tests/t08a_lcd_oracle.rs::gfx_through_lcd_display_adapter_matches_c_oracle_and_tests_screen_and_remote<br>ab1d832 rust/crates/vna-core/tests/t08a_gfx_oracle.rs::h_gfx_primitives_and_cells_match_c_oracle | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | H4 uses ST7796S. |
| BRD-LCD-H4 | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | a73b511 rust/crates/vna-drivers/tests/t08a_lcd_oracle.rs::st7796s_matches_c_oracle<br>a73b511 rust/crates/vna-drivers/tests/t08a_lcd_oracle.rs::gfx_through_lcd_display_adapter_matches_c_oracle_and_tests_screen_and_remote<br>ab1d832 rust/crates/vna-core/tests/t08a_gfx_oracle.rs::h4_gfx_primitives_and_cells_match_c_oracle | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | H uses ILI9341 or ST7789. |
| BRD-CONSOLE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-USB-ID | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-USB-CDC | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-DFU | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-RTC | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-VBAT | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-SWITCHES | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |  |
| BRD-M4DSP | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | Cortex-M0 uses the scalar DSP path. |
| BRD-DISABLED | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | These optional capabilities are disabled on both targets. |

## Retained C integration

These rows extend the feature matrix with integration checks for the retained C backend in [decision revision 3](DECISION.md) at `0371d49`. The C baseline maps identify the existing components. Evidence here must cover their integration with the Rust executor and board boundary on H and H4. The Rust device drivers and filesystem ownership wrapper have their functional rows above.

| Component ID | C input and integration scope | H host test | H build or emulation | H simulation | H hardware | H4 host test | H4 build or emulation | H4 simulation | H4 hardware |
|---|---|---|---|---|---|---|---|---|---|
| RET-CHIBIOS-KERNEL | ChibiOS kernel, target CPU port and RT OSAL. Verify boot and tick. Retained IRQ handlers have no Rust wakers. When both tasks are idle, the executor masks IRQs and rechecks input queues, timers and interrupt flags before WFI. Verify wakeup across that boundary. Size the ChibiOS main stack with `USE_PROCESS_STACKSIZE` under E5 and verify the Rust build omits `waThread1`. `Makefile:117–136`, `main.c:334,3602–3608,3694`, decision §1 and §7 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-CHIBIOS-HAL | STM32 HAL initialization, serial and USB low-level/CDC paths and interrupt-driven queues. Verify that the executor uses `TIME_IMMEDIATE` non-blocking calls. During synchronous FatFs calls, check USB backpressure and byte loss when the 64-byte USART1 queue fills without flow control. `Makefile:117–129,151–171`, `halconf.h:134–163,298–322`, `main.c:3329–3381`, decision §1 and §4 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-BOARD | Board GPIO presets, system clocks and ROM handoff. H checks reset magic or lever in early init. H4 early init sets clocks and its explicit DFU path reads the ROM vector. Verify that Rust quiesces DMA and peripherals before calling `boardDFUEnter()` on H4. `NANOVNA_STM32_F072/board.c:65–110`, `NANOVNA_STM32_F303/board.c:65–85`, decision §2 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-HARDWARE | `hardware.c` target selection, retained TIM3 setup and start functions, and the C-to-Rust board ABI. Verify one C `main()` calls the Rust entry after board initialization and Rust exports `config` with the C layout of `config_t` for USB and ADC. `hardware.c:25–129`, `Makefile:167,253–257`, `nanovna.h:1039–1057,1090`, decision §1 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-I2C | Register I2C transfer and timing driver beneath the Rust synthesizer and codec protocols. `hardware.c:35–43`, `hardware.h:50–82` | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-I2S | Register I2S2 RX and half/full DMA interrupt. Verify that `i2s_lld_serve_rx_interrupt` hands each half-buffer to the accumulators without locking. Exercise sample ordering, overruns and IRQ timing under E2. `hardware.c:67–75`, `hardware.h:276–280`, `NANOVNA_STM32_F072/i2s.c:23–65`, `NANOVNA_STM32_F303/i2s.c:23–65`, `main.c:1193–1219`, decision §1 and §7 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-ADC | Register ADC and touch watchdog. Verify that retained TIM3 triggers the watchdog and that Rust `handle_touch_interrupt` records the event and masks the watchdog until the executor serves it. Both ADC drivers read `config._vbat_offset` from the Rust-exported object. `hardware.c:25–33,109–129`, `hardware.h:30–45`, `NANOVNA_STM32_F072/adc_v1.c:122,157`, `NANOVNA_STM32_F303/adc_v3.c:205,241`, decision §1 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-DAC | DAC register backend and enabled callers on H4. The default H build disables the DAC console and brightness control and drops the unreferenced DAC sections at link time. `hardware.c:57–65`, `main.c:3622–3626`, `nanovna.h:42–49`, `ui.c:1424–1428` | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | NOT APPLICABLE | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-RTC | Target RTC initialization, source fallback, time/calibration and backup domain access. Verify the `get_fattime` seam from FatFs through the retained RTC reading via `rtc_get_FAT`. `hardware.c:45–55`, `hardware.h:92–151`, `lcd.c:1435–1437`, decision §1 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-EXTI | Target EXTI driver and input edge delivery. Verify that Rust `handle_button_interrupt` records the edge. `hardware.c:100–107`, `NANOVNA_STM32_F072/exti_v1.c:23–65`, `NANOVNA_STM32_F303/exti_v1.c:23–86`, `ui.c:4079–4083,4131–4145`, decision §1 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-FLASH | Register erase, program, read and failure status across the bounded saved-data API. `hardware.c:77–82`, `hardware.h:171–205` | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-GPIO | Register pin configuration and I/O wired to the board boundary. `hardware.c:84–91`, `hardware.h:215–268` | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-DMA | Retained DMA register layer. New SPI1 and DMA integration under `rust/` provides asynchronous display transfers and blocking FatFs transfers after display DMA completes. Verify shared bus ownership, F303 audio and display/SD workspace buffers in main SRAM, and the linker assertion that excludes CCM. `hardware.c:93–98`, `hardware.h:273–295`, decision §1 and §8 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-USBCFG | Application descriptor and endpoint configuration, UID and CDC callbacks feeding the Rust byte pipe. Verify serial descriptor selection via `config._vna_mode` on the Rust-exported `config_t` object. `usbcfg.c:35–141,150–259,273–356` (UID check at line 255), `nanovna.h:1421`, decision §1 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-FATFS | Synchronous FatFs C library and target filesystem options. Verify all six hooks individually (`disk_initialize`, `disk_status`, `disk_read`, `disk_write`, `disk_ioctl`, `get_fattime`), shared bus ownership and blocking SPI after display DMA, and volume/file lifetimes including detach on close failure. Exercise FAT on both targets and writable exFAT and LFN on H4. `Makefile:159–160`, `FatFs/ff.c:3694–3741,4241–4280`, `FatFs/ff.h:27–33`, `FatFs/ffconf_072.h:116,234`, `FatFs/ffconf_303.h:116–117,234`, `lcd.c:1435–1441,1539–1545,1583,1631` (C baseline hooks), decision §1 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
| RET-LIBGCC | Retained compiler helpers and newlib `libg_nano.a` for `strchr` and `mem*` dependencies (104 B H, 88 B H4 in the C maps). Verify under E1 that libgcc supplies every linked `__aeabi_*` routine and that the image links no second float runtime. Check the F072 audio IRQ software-float instruction and stack costs under E2 and E5. [C link maps](BASELINE.md#flash-by-linked-input), decision §2 and §7 | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED | UNIMPLEMENTED |
