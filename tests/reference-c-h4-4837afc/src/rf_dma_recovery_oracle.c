/* Source-pinned later-C (4837afc) NanoVNA-H4 (NANOVNA_F303) RF/DMA recovery oracle.
 * Exercises unmodified 4837afc C sources across f091a82, 95247c4, c373b72, 0a0134a, 5e425ac. */
#include "h4_includes.h"
#include "h4_mocks_io.h"
#include "h4_mocks_rf.h"

static const char *recovery_name(uint8_t r) {
  switch (r) {
    case RECOVERY_IDLE: return "RECOVERY_IDLE";
    case RECOVERY_DISPLAY_GRID: return "RECOVERY_DISPLAY_GRID";
    case RECOVERY_FROZEN_GRID: return "RECOVERY_FROZEN_GRID";
    case RECOVERY_VERIFY_DMA: return "RECOVERY_VERIFY_DMA";
    default: return "UNKNOWN";
  }
}

static const char *export_name(touchstone_capture_t e) {
  switch (e) {
    case TOUCHSTONE_READY: return "TOUCHSTONE_READY";
    case TOUCHSTONE_RESTORE_TIME: return "TOUCHSTONE_RESTORE_TIME";
    case TOUCHSTONE_MISSING_CHANNEL: return "TOUCHSTONE_MISSING_CHANNEL";
    case TOUCHSTONE_UNAVAILABLE: return "TOUCHSTONE_UNAVAILABLE";
    default: return "UNKNOWN";
  }
}

static void print_json_str(const char *s) {
  putchar('"');
  for (; *s; ++s) {
    if (*s == '"' || *s == '\\') { putchar('\\'); putchar(*s); }
    else if (*s == '\r') fputs("\\r", stdout);
    else if (*s == '\n') fputs("\\n", stdout);
    else putchar(*s);
  }
  putchar('"');
}

static void print_u32_array(const uint32_t *a, unsigned n) {
  putchar('[');
  for (unsigned i = 0; i < n; ++i) printf("%s%u", i ? ", " : "", a[i]);
  putchar(']');
}

static void print_hex_array(const uint32_t *a, unsigned n) {
  putchar('[');
  for (unsigned i = 0; i < n; ++i) printf("%s\"0x%08x\"", i ? ", " : "", a[i]);
  putchar(']');
}

static bool g_first = true;
static void begin_case(const char *id, const char *commits) {
  printf("%s    {\n      \"id\": \"%s\",\n      \"source_commits\": \"%s\",\n",
         g_first ? "" : ",\n", id, commits);
  g_first = false;
}
static void end_case(void) { printf("    }"); }

/* Scenarios 1-3: Stalled DMA -> callback -> bounded validation + suppression (f091a82). */
static void case_dma_stall_import(int mode) {
  /* mode 0: partial S1P on frozen 1-pt scan (bw=511); mode 1: valid CAL (45 pt, bw=0); mode 2: partial CAL (uncal 401 pt). */
  const char *ids[3] = {
    "dma_stall_partial_s1p_frozen_bw511",
    "dma_stall_cal_import_running_time_domain_401",
    "dma_stall_partial_cal_import_uncalibrated_default101"
  };
  bool cal_file = mode != 0;
  bool partial_cal = mode == 2;
  reset_host_state();
  g_inject_sample = true;
  props_mode |= DOMAIN_TIME;
  if (cal_file) {
    properties_t file = current_props;
    file.magic = PROPERTIES_MAGIC;
    file._frequency0 = 4000000u;
    file._sweep_points = 401u;
    file.checksum = properties_checksum(&file);
    sd_load_bytes(&file, sizeof(file));
    if (partial_cal) g_media_limit = 512;
    sweep_mode |= SWEEP_ENABLE;
  } else {
    char *one_point[] = {"8000000", "8000000", "1", "7"};
    cmd_scan(4, one_point);
    char file[4096];
    size_t len = build_snp_text(file, sizeof(file), 51, false);
    sd_load_bytes(file, len);
    g_media_limit = 256;
  }
  g_sweep_sample_calls = 0;
  g_stall_after_samples = cal_file ? 7 : 0;
  g_deliver_dma = true;
  config._bandwidth = cal_file ? 0 : 511;
  uint16_t expected_wait_reset = (uint16_t)(config._bandwidth + 2u);
  systime_t start = host_systime = UINT32_MAX - MS2ST(1);
  reset_sleep_log();
  open_import(cal_file ? FMT_CAL_FILE : FMT_S1P_FILE, cal_file ? "NEW.CAL" : "BAD.S1P");
  systime_t import_elapsed = host_systime - start;
  unsigned wakes_after_import = g_stall_wakes;
  uint8_t state_after_import = recovery_grid;
  bool unavail_after_import = sweep_capture_unavailable();
  bool lcd_has_unavail = strstr(g_lcd_log, TRACE_UNAVAILABLE) != NULL;
  bool lcd_has_uncal = strstr(g_lcd_log, "uncalibrated") != NULL;
  uint32_t freq0_after = getFrequency(0);
  uint16_t pts_after = sweep_points;
  bool sweep_en_after = (sweep_mode & SWEEP_ENABLE) != 0;

  /* Verify incomplete capture suppression across shell, plot, markers, stored trace, export. */
  char queries[][48] = {
    "data 0", "data 1", "scan 1000000 3000000 21 7",
    "scan_bin 1000000 3000000 21 7", "dump", "freq 10000000"
  };
  bool all_queries_trace_unavail = true;
  for (unsigned i = 0; i < ARRAY_COUNT(queries); ++i) {
    run_queued_command(queries[i]);
    if (strcmp(g_shell_out, TRACE_UNAVAILABLE VNA_SHELL_NEWLINE_STR) != 0) all_queries_trace_unavail = false;
  }
  char cal_q[] = "data 2";
  run_queued_command(cal_q);
  bool data2_readable = g_shell_out_len > 0 && strstr(g_shell_out, TRACE_UNAVAILABLE) == NULL;
  char cal_open[] = "cal open";
  run_queued_command(cal_open);
  bool cal_open_acq_unavail = strcmp(g_shell_out, ACQUISITION_UNAVAILABLE VNA_SHELL_NEWLINE_STR) == 0;

  reset_lcd_capture();
  trace_index[0][0].x = 123;
  request_to_redraw(REDRAW_PLOT | REDRAW_AREA);
  draw_all();
  bool plot_suppressed = (trace_index[0][0].x == 123) && (strstr(g_lcd_log, TRACE_UNAVAILABLE) != NULL);

  enabled_store_trace = 0;
  toogleStoredTrace(0);
  bool store_suppressed = (enabled_store_trace == 0);
  bool pickup_suppressed = !touch_pickup_marker(OFFSETX + 10, OFFSETY + 10);
  touchstone_capture_t exp_res = prepare_touchstone_export(SWEEP_CH0_MEASURE);
  unsigned char existing[] = "previous export";
  sd_load_bytes(existing, sizeof(existing));
  reset_lcd_capture();
  ui_save_file("existing", FMT_S2P_FILE);
  bool export_blocked = (strcmp(g_msgbox_txt, TRACE_UNAVAILABLE) == 0) && g_mounts == 0 && g_sd_write_calls == 0;

  /* Callback gating: non-transfer IRQ(0) does nothing (1 ms sleep); HTIF triggers 1 bounded retry. */
  reset_sleep_log();
  i2s_lld_serve_rx_interrupt(0);
  bool ready_after_irq0 = recovery_dma_ready;
  thread1_loop_step();
  unsigned wakes_after_irq0 = g_stall_wakes;
  uint32_t idle_wait_sleep_ms = g_sleep_ms_count ? g_sleep_ms_log[0] : 0;

  systime_t retry_t0 = host_systime;
  i2s_lld_serve_rx_interrupt(STM32_DMA_ISR_HTIF);
  bool ready_after_htif = recovery_dma_ready;
  thread1_loop_step();
  systime_t retry_elapsed = host_systime - retry_t0;
  unsigned wakes_after_retry = g_stall_wakes;
  bool still_unavail_after_retry = sweep_capture_unavailable() && !recovery_dma_ready && !measurement_io_active;

  /* Full DMA resumes -> HTIF permits bounded validation -> recovers completely. */
  g_stall_after_samples = -1;
  for (int m = 0; m < MARKERS_MAX; ++m) markers[m].enabled = false;
  g_sweep_sample_calls = 0;
  g_mock_s11[0] = 0.625f; g_mock_s21[1] = -0.5f;
  i2s_lld_serve_rx_interrupt(STM32_DMA_ISR_HTIF);
  thread1_loop_step();
  bool recovered = (recovery_grid == RECOVERY_IDLE) && !sweep_capture_unavailable() && !measurement_io_active;
  bool export_restored = false;
  if (!cal_file) {
    ui_save_file("restored", FMT_S2P_FILE);
    g_sd_buf[g_sd_size] = '\0';
    export_restored = strstr((char *)g_sd_buf, "8000000  0.625000000") != NULL;
  }

  begin_case(ids[mode], "f091a82+95247c4");
  printf("      \"bandwidth_setting\": %u,\n", (unsigned)config._bandwidth);
  printf("      \"dsp_wait_reset\": %u,\n", (unsigned)expected_wait_reset);
  printf("      \"import_elapsed_ticks\": %u,\n", (unsigned)import_elapsed);
  printf("      \"wakes_after_import\": %u,\n", wakes_after_import);
  printf("      \"state_after_import\": \"%s\",\n", recovery_name(state_after_import));
  printf("      \"trace_unavailable_after_import\": %s,\n", unavail_after_import ? "true" : "false");
  printf("      \"lcd_trace_unavailable\": %s,\n", lcd_has_unavail ? "true" : "false");
  printf("      \"lcd_uncalibrated\": %s,\n", lcd_has_uncal ? "true" : "false");
  printf("      \"freq0_after_import_hz\": %u,\n", (unsigned)freq0_after);
  printf("      \"sweep_points_after_import\": %u,\n", (unsigned)pts_after);
  printf("      \"sweep_enabled_after_import\": %s,\n", sweep_en_after ? "true" : "false");
  printf("      \"shell_queries_trace_unavailable\": %s,\n", all_queries_trace_unavail ? "true" : "false");
  printf("      \"data2_cal_readable\": %s,\n", data2_readable ? "true" : "false");
  printf("      \"cal_open_acquisition_unavailable\": %s,\n", cal_open_acq_unavail ? "true" : "false");
  printf("      \"plot_suppressed\": %s,\n", plot_suppressed ? "true" : "false");
  printf("      \"stored_trace_suppressed\": %s,\n", store_suppressed ? "true" : "false");
  printf("      \"marker_pickup_suppressed\": %s,\n", pickup_suppressed ? "true" : "false");
  printf("      \"export_status\": \"%s\",\n", export_name(exp_res));
  printf("      \"export_blocked_no_sd_io\": %s,\n", export_blocked ? "true" : "false");
  printf("      \"ready_after_irq0\": %s,\n", ready_after_irq0 ? "true" : "false");
  printf("      \"wakes_after_irq0\": %u,\n", wakes_after_irq0);
  printf("      \"idle_wait_sleep_ms\": %u,\n", idle_wait_sleep_ms);
  printf("      \"ready_after_htif\": %s,\n", ready_after_htif ? "true" : "false");
  printf("      \"retry_elapsed_ticks\": %u,\n", (unsigned)retry_elapsed);
  printf("      \"wakes_after_retry\": %u,\n", wakes_after_retry);
  printf("      \"still_unavailable_after_failed_retry\": %s,\n", still_unavail_after_retry ? "true" : "false");
  printf("      \"recovered_idle\": %s,\n", recovered ? "true" : "false");
  printf("      \"samples_on_recovery\": %d,\n", g_sweep_sample_calls);
  printf("      \"p_sweep_after_recovery\": %u,\n", (unsigned)p_sweep);
  printf("      \"fft_calls_after_recovery\": %d,\n", g_fft_calls);
  printf("      \"frozen_after_recovery\": %s,\n", sweep_capture_is_frozen() ? "true" : "false");
  printf("      \"s2p_export_restored\": %s\n", export_restored ? "true" : "false");
  end_case();
}

/* Scenarios 4-5: Valid S2P import while DMA remains stopped -> RECOVERY_VERIFY_DMA (95247c4). */
static void case_valid_s2p_while_dma_stopped(bool resume_after) {
  reset_host_state();
  g_inject_sample = true;
  g_stall_after_samples = 0;
  properties_t cal = current_props;
  cal.magic = PROPERTIES_MAGIC;
  cal.checksum = properties_checksum(&cal);
  sd_load_bytes(&cal, sizeof(cal));
  open_import(FMT_CAL_FILE, "TEST.CAL");
  CHECK(sweep_capture_unavailable());

  char file[4096];
  size_t len = build_snp_text(file, sizeof(file), 21, true);
  sd_load_bytes(file, len);
  open_import(FMT_S2P_FILE, "TEST.S2P");
  uint8_t state_after_s2p = recovery_grid;
  bool unavail_after_s2p = sweep_capture_unavailable();
  bool frozen_after_s2p = sweep_capture_is_frozen();
  unsigned wakes_base = g_stall_wakes;
  float held[2][SWEEP_POINTS_MAX][2];
  memcpy(held, measured, sizeof(held));

  /* Imported frequency data stays readable & exportable without DMA. */
  char data_cmd[] = "data 0";
  run_queued_command(data_cmd);
  float re = 0.0f, im = 0.0f;
  bool data0_matches = (sscanf(g_shell_out, "%f %f", &re, &im) == 2)
                       && fabsf(re - 0.1f) < 1e-6f && fabsf(im + 0.2f) < 1e-6f;
  touchstone_capture_t exp_res = prepare_touchstone_export(SWEEP_CH0_MEASURE | SWEEP_CH1_MEASURE);
  reset_sd_mock();
  ui_save_file("held", FMT_S2P_FILE);
  bool s2p_exported_no_dma = (g_sd_write_calls > 0) && (g_stall_wakes == wakes_base);
  reset_lcd_capture();
  request_to_redraw(REDRAW_PLOT | REDRAW_AREA);
  draw_all();
  bool plot_not_suppressed = strstr(g_lcd_log, TRACE_UNAVAILABLE) == NULL;

  /* Physical acquisitions remain gated with ACQUISITION_UNAVAILABLE. */
  char gated[][48] = {
    "scan 1000000 21000000 21 7", "scan_bin 1000000 21000000 21 7",
    "dump", "cal load", "cal open", "cal short", "cal thru", "cal isoln"
  };
  uint16_t prior_cal_status = cal_status;
  bool all_acq_gated = true;
  for (unsigned i = 0; i < ARRAY_COUNT(gated); ++i) {
    run_queued_command(gated[i]);
    if (strcmp(g_shell_out, ACQUISITION_UNAVAILABLE VNA_SHELL_NEWLINE_STR) != 0) all_acq_gated = false;
  }
  selection = 0;
  reset_lcd_capture();
  menu_calop_acb(CAL_OPEN, NULL);
  bool ui_cal_gated = (selection == 0) && (strstr(g_lcd_log, ACQUISITION_UNAVAILABLE) != NULL)
                      && (cal_status == prior_cal_status) && (g_stall_wakes == wakes_base);
  char cal_stat[] = "cal";
  run_queued_command(cal_stat);
  bool cal_status_readable = g_shell_out_len > 0 && strstr(g_shell_out, "unavailable") == NULL;

  uint8_t state_after_resume = recovery_grid;
  bool unavail_after_resume = sweep_capture_unavailable();
  if (resume_after) {
    char cmd_res[] = "resume";
    VNAShell_executeLine(cmd_res);
    if (shell_function) thread1_loop_step();
    thread1_loop_step();
    state_after_resume = recovery_grid;
    unavail_after_resume = sweep_capture_unavailable();
  }

  /* Single HTIF while DMA still stalled runs bounded probe/retry and does not clear fault. */
  systime_t probe_t0 = host_systime;
  i2s_lld_serve_rx_interrupt(STM32_DMA_ISR_HTIF);
  thread1_loop_step();
  systime_t probe_elapsed = host_systime - probe_t0;
  unsigned wakes_after_probe = g_stall_wakes - wakes_base;
  bool still_pending_after_probe = (recovery_grid != RECOVERY_IDLE);
  bool held_preserved_after_probe = (memcmp(measured, held, sizeof(held)) == 0);

  /* Full DMA returns -> TCIF triggers bounded verification (or remeasure if resumed). */
  g_stall_after_samples = -1;
  g_deliver_dma = true;
  i2s_lld_serve_rx_interrupt(STM32_DMA_ISR_TCIF);
  thread1_loop_step();
  bool recovered_idle = (recovery_grid == RECOVERY_IDLE) && !measurement_io_active;
  bool held_preserved_after_verify = (memcmp(measured, held, sizeof(held)) == 0);

  begin_case(resume_after ? "valid_s2p_import_then_resume_while_dma_stopped"
                          : "valid_s2p_import_while_dma_stopped_paused", "95247c4");
  printf("      \"state_after_s2p\": \"%s\",\n", recovery_name(state_after_s2p));
  printf("      \"trace_unavailable_after_s2p\": %s,\n", unavail_after_s2p ? "true" : "false");
  printf("      \"frozen_after_s2p\": %s,\n", frozen_after_s2p ? "true" : "false");
  printf("      \"data0_matches_import\": %s,\n", data0_matches ? "true" : "false");
  printf("      \"export_status\": \"%s\",\n", export_name(exp_res));
  printf("      \"s2p_exported_without_dma\": %s,\n", s2p_exported_no_dma ? "true" : "false");
  printf("      \"plot_not_suppressed\": %s,\n", plot_not_suppressed ? "true" : "false");
  printf("      \"physical_acquisitions_gated\": %s,\n", all_acq_gated ? "true" : "false");
  printf("      \"ui_cal_gated\": %s,\n", ui_cal_gated ? "true" : "false");
  printf("      \"cal_status_readable\": %s,\n", cal_status_readable ? "true" : "false");
  printf("      \"resumed\": %s,\n", resume_after ? "true" : "false");
  printf("      \"state_after_resume\": \"%s\",\n", recovery_name(state_after_resume));
  printf("      \"trace_unavailable_after_resume\": %s,\n", unavail_after_resume ? "true" : "false");
  printf("      \"failed_probe_elapsed_ticks\": %u,\n", (unsigned)probe_elapsed);
  printf("      \"failed_probe_wakes\": %u,\n", wakes_after_probe);
  printf("      \"still_pending_after_failed_probe\": %s,\n", still_pending_after_probe ? "true" : "false");
  printf("      \"imported_data_preserved_after_failed_probe\": %s,\n", held_preserved_after_probe ? "true" : "false");
  printf("      \"recovered_idle\": %s,\n", recovered_idle ? "true" : "false");
  printf("      \"imported_data_preserved_after_verify\": %s,\n", held_preserved_after_verify ? "true" : "false");
  printf("      \"samples_after_verify\": %d,\n", g_sweep_sample_calls);
  printf("      \"sweep_enabled_after_verify\": %s\n", (sweep_mode & SWEEP_ENABLE) ? "true" : "false");
  end_case();
}

/* Scenario 6: Coordinated RF I2C failure & recovery on boot + band-change codec NACK (c373b72, 0a0134a). */
static void case_rf_i2c_coordinated_recovery(void) {
  reset_host_state();
  sweep_mode |= SWEEP_ENABLE;
  g_fail_addr = SI5351_I2C_ADDR;
  si5351_init();
  bool boot_failed = rf_i2c_failed && (current_freq == 0) && (g_failed_writes == 1);
  tlv320aic3204_init();
  unsigned codec_writes_skipped = g_codec_writes;

  /* Bus recovers: thread1_loop_step() reinitializes without requiring any DMA IRQ. */
  g_fail_addr = -1;
  reset_rf_log();
  reset_sleep_log();
  thread1_loop_step();
  bool boot_recovered = !rf_i2c_failed && (current_freq == XTALFREQ) && (current_band == 0)
                        && (g_codec_page == 1) && !g_codec_reset_pending;
  unsigned boot_codec_writes = g_codec_writes;
  systime_t boot_reset_delay_ticks = g_codec_reset_elapsed_ticks;
  unsigned boot_timing_n = g_timing_changes;
  uint32_t boot_timings[4] = {0};
  for (unsigned i = 0; i < boot_timing_n && i < 4; ++i) boot_timings[i] = g_timings_log[i];
  unsigned boot_sleep_n = g_sleep_ms_count;
  uint32_t boot_sleeps[4] = {0};
  for (unsigned i = 0; i < boot_sleep_n && i < 4; ++i) boot_sleeps[i] = g_sleep_ms_log[i];

  /* Band change fails on codec gain write -> resets Si5351 cache; failed codec retry skips 200 ms sleep. */
  CHECK(si5351_set_frequency(XTALFREQ, 0) >= 0);
  g_fail_addr = AIC3204_ADDR;
  int band_rc = si5351_set_frequency(700000000u, SI5351_CLK_DRIVE_STRENGTH_AUTO);
  bool cache_cleared = (band_rc < 0) && rf_i2c_failed && (current_freq == 0) && (current_band == 0);
  reset_sleep_log();
  reset_rf_log();
  thread1_loop_step();
  bool codec_retry_still_failed = rf_i2c_failed;
  unsigned failed_retry_sleep_n = g_sleep_ms_count;
  uint32_t failed_retry_sleeps[4] = {0};
  for (unsigned i = 0; i < failed_retry_sleep_n && i < 4; ++i) failed_retry_sleeps[i] = g_sleep_ms_log[i];
  unsigned failed_retry_tick_sleeps = g_sleep_ticks_count;

  /* Bus recovers -> next loop step succeeds and 700 MHz band change succeeds. */
  g_fail_addr = -1;
  reset_sleep_log();
  reset_rf_log();
  thread1_loop_step();
  bool final_rf_ok = !rf_i2c_failed && (si5351_set_frequency(700000000u, SI5351_CLK_DRIVE_STRENGTH_AUTO) >= 0)
                     && (current_freq == 700000000u) && (current_band != 0);

  begin_case("rf_i2c_boot_and_band_change_coordinated_recovery", "c373b72+0a0134a");
  printf("      \"boot_nack_short_circuited\": %s,\n", boot_failed ? "true" : "false");
  printf("      \"codec_writes_skipped_when_synth_failed\": %u,\n", codec_writes_skipped);
  printf("      \"boot_recovered_without_dma_irq\": %s,\n", boot_recovered ? "true" : "false");
  printf("      \"boot_h4_codec_i2c_writes\": %u,\n", boot_codec_writes);
  printf("      \"codec_post_reset_delay_ticks\": %u,\n", (unsigned)boot_reset_delay_ticks);
  printf("      \"recovery_i2c_timings\": "); print_hex_array(boot_timings, boot_timing_n < 4 ? boot_timing_n : 4); printf(",\n");
  printf("      \"recovery_success_sleeps_ms\": "); print_u32_array(boot_sleeps, boot_sleep_n < 4 ? boot_sleep_n : 4); printf(",\n");
  printf("      \"band_change_codec_nack_cleared_cache\": %s,\n", cache_cleared ? "true" : "false");
  printf("      \"failed_codec_retry_stayed_failed\": %s,\n", codec_retry_still_failed ? "true" : "false");
  printf("      \"failed_codec_retry_tick_sleeps\": %u,\n", failed_retry_tick_sleeps);
  printf("      \"failed_codec_retry_sleeps_ms\": "); print_u32_array(failed_retry_sleeps, failed_retry_sleep_n < 4 ? failed_retry_sleep_n : 4); printf(",\n");
  printf("      \"final_recovery_and_700mhz_ok\": %s\n", final_rf_ok ? "true" : "false");
  end_case();
}

/* Scenario 7: Paused generator frequency & power replay across RF I2C recovery (0a0134a). */
static void case_rf_i2c_paused_generator_replay(void) {
  reset_host_state();
  si5351_init();
  tlv320aic3204_init();
  current_props._power = 1;
  char *freq_args[] = {"40000000"};
  cmd_freq(1, freq_args);
  CHECK(!(sweep_mode & SWEEP_ENABLE) && si5351_get_frequency() == 40000000u);

  /* Power write fails -> replies "err: i2c", records requested power = 3, masks reported freq. */
  g_fail_addr = SI5351_I2C_ADDR;
  reset_shell();
  char *pwr_args[] = {"3"};
  cmd_power(1, pwr_args);
  char power_err_reply[64];
  copy_str(power_err_reply, sizeof(power_err_reply), g_shell_out);
  uint32_t freq_while_failed = si5351_get_frequency();
  uint8_t recorded_power = current_props._power;

  /* Bus recovers -> thread1_loop_step() enters RECOVERY_VERIFY_DMA and replays 40 MHz + power 3. */
  g_fail_addr = -1;
  thread1_loop_step();
  uint8_t state_after_reinit = recovery_grid;
  uint32_t freq_after_reinit = si5351_get_frequency();
  uint8_t drive_reg_after_reinit = (uint8_t)(g_si_regs[SI5351_REG_17_CLK1_CONTROL] & 3u);

  /* DMA callback verifies codec clock -> RECOVERY_IDLE; identical set_power(3) now hits cache. */
  i2s_lld_serve_rx_interrupt(STM32_DMA_ISR_HTIF);
  thread1_loop_step();
  bool idle_after_verify = (recovery_grid == RECOVERY_IDLE);
  g_si_i2c_txns = 0;
  set_power(3);
  int cached_power_txns = g_si_i2c_txns;

  /* Failed freq 50000000 replays 50 MHz (not XTALFREQ or 40 MHz) at drive 3 on recovery. */
  freq_args[0] = "50000000";
  g_fail_addr = SI5351_I2C_ADDR;
  reset_shell();
  cmd_freq(1, freq_args);
  char freq_err_reply[64];
  copy_str(freq_err_reply, sizeof(freq_err_reply), g_shell_out);
  g_fail_addr = -1;
  thread1_loop_step();
  uint32_t freq_after_50m_replay = si5351_get_frequency();
  uint8_t power_after_50m_replay = current_power;

  begin_case("rf_i2c_paused_generator_freq_and_power_replay", "c373b72+0a0134a");
  printf("      \"power_fault_reply\": "); print_json_str(power_err_reply); printf(",\n");
  printf("      \"freq_reported_while_failed_hz\": %u,\n", (unsigned)freq_while_failed);
  printf("      \"recorded_power_during_fault\": %u,\n", (unsigned)recorded_power);
  printf("      \"state_after_paused_reinit\": \"%s\",\n", recovery_name(state_after_reinit));
  printf("      \"replayed_freq_hz\": %u,\n", (unsigned)freq_after_reinit);
  printf("      \"replayed_clk1_drive_bits\": %u,\n", (unsigned)drive_reg_after_reinit);
  printf("      \"idle_after_dma_verify\": %s,\n", idle_after_verify ? "true" : "false");
  printf("      \"redundant_set_power_i2c_txns\": %d,\n", cached_power_txns);
  printf("      \"freq_fault_reply\": "); print_json_str(freq_err_reply); printf(",\n");
  printf("      \"replayed_new_freq_hz\": %u,\n", (unsigned)freq_after_50m_replay);
  printf("      \"replayed_new_freq_power\": %u\n", (unsigned)power_after_50m_replay);
  end_case();
}

/* Scenario 8: Mid-sweep I2C fault during scan_bin and cal_collect (c373b72). */
static void case_rf_i2c_mid_sweep_and_cal_fault(void) {
  reset_host_state();
  g_inject_sample = true;
  g_nack_channel = 1; /* CH1 select fails on first point */
  reset_shell();
  char *scan_args[] = {"1000000", "21000000", "21", "7"};
  cmd_scan_bin(4, scan_args);
  char scan_bin_reply[64];
  copy_str(scan_bin_reply, sizeof(scan_bin_reply), g_shell_out);
  bool scan_failed_rf = rf_i2c_failed;
  uint8_t state_after_scan = recovery_grid;
  int samples_before_abort = g_sweep_sample_calls;
  uint16_t p_sweep_after_scan = p_sweep;
  touchstone_capture_t exp_after_scan = prepare_touchstone_export(SWEEP_CH0_MEASURE);
  reset_shell();
  cmd_data(0, NULL);
  char data0_reply[64];
  copy_str(data0_reply, sizeof(data0_reply), g_shell_out);

  /* Stage 1: coordinated RF re-init clears rf_i2c_failed, keeps RECOVERY_FROZEN_GRID. */
  g_nack_channel = -1;
  thread1_loop_step();
  bool stage1_reinit_only = !rf_i2c_failed && sweep_capture_unavailable() && (recovery_grid == RECOVERY_FROZEN_GRID);

  /* Stage 2: DMA callback permits bounded remeasure -> restores frozen 21-pt grid. */
  i2s_lld_serve_rx_interrupt(STM32_DMA_ISR_HTIF);
  thread1_loop_step();
  bool stage2_recovered = !sweep_capture_unavailable() && sweep_capture_is_frozen()
                          && (p_sweep == 21u) && (g_sweep_sample_calls == 1 + 2 * 21);

  /* Failed cal_collect(CAL_OPEN) on a mismatched grid preserves prior cal state & bandwidth. */
  g_nack_channel = 0;
  cal_frequency0 = 1234567u;
  cal_status = CALSTAT_LOAD;
  cal_data[CAL_OPEN][0][0] = 0.875f;
  uint16_t saved_bw = config._bandwidth;
  bool cal_ok = cal_collect(CAL_OPEN);
  bool cal_preserved = !cal_ok && rf_i2c_failed && sweep_capture_unavailable()
                       && (cal_frequency0 == 1234567u)
                       && (cal_status == (CALSTAT_LOAD | CALSTAT_INTERPOLATED))
                       && (cal_data[CAL_OPEN][0][0] == 0.875f)
                       && (config._bandwidth == saved_bw);

  begin_case("rf_i2c_mid_sweep_scan_bin_and_cal_collect", "c373b72");
  printf("      \"scan_bin_fault_reply\": "); print_json_str(scan_bin_reply); printf(",\n");
  printf("      \"rf_i2c_failed_after_scan\": %s,\n", scan_failed_rf ? "true" : "false");
  printf("      \"state_after_scan_fault\": \"%s\",\n", recovery_name(state_after_scan));
  printf("      \"samples_before_abort\": %d,\n", samples_before_abort);
  printf("      \"p_sweep_after_scan_fault\": %u,\n", (unsigned)p_sweep_after_scan);
  printf("      \"export_after_scan_fault\": \"%s\",\n", export_name(exp_after_scan));
  printf("      \"data0_after_scan_fault\": "); print_json_str(data0_reply); printf(",\n");
  printf("      \"stage1_reinit_waits_for_dma\": %s,\n", stage1_reinit_only ? "true" : "false");
  printf("      \"stage2_dma_restores_frozen_grid\": %s,\n", stage2_recovered ? "true" : "false");
  printf("      \"cal_collect_failed_preserved_prior_cal\": %s\n", cal_preserved ? "true" : "false");
  end_case();
}

/* Scenario 9: Paused export gating during I2C recovery + power breaks active sweep (5e425ac). */
static void case_paused_export_and_power_break(void) {
  reset_host_state();
  trace[0].enabled = true; trace[0].channel = 0;
  capture_flags = SWEEP_CH0_MEASURE;
  rf_i2c_failed = true;
  g_stall_after_samples = 0;
  thread1_loop_step();
  uint8_t state_paused = recovery_grid;
  touchstone_capture_t ch0_exp = prepare_touchstone_export(SWEEP_CH0_MEASURE);

  const unsigned char existing[] = "existing measurement";
  sd_load_bytes(existing, sizeof(existing));
  reset_lcd_capture();
  ui_save_file("existing", FMT_S2P_FILE);
  bool s2p_missing_ch_blocked = (strcmp(g_msgbox_txt, TRACE_UNAVAILABLE) == 0);

  props_mode |= DOMAIN_TIME;
  reset_lcd_capture();
  ui_save_file("existing", FMT_S1P_FILE);
  bool td_s1p_blocked = (strcmp(g_msgbox_txt, TRACE_UNAVAILABLE) == 0);
  bool no_sd_or_dma = (g_mounts == 0) && (g_sd_write_calls == 0) && (g_stall_wakes == 0)
                      && (g_sd_size == sizeof(existing)) && !memcmp(g_sd_buf, existing, sizeof(existing));

  /* power breaks an active sweep without entering sweep() or WFI. */
  reset_host_state();
  sweep_mode = SWEEP_ENABLE;
  current_props._power = 0;
  char pwr_line[] = "power 2";
  VNAShell_executeLine(pwr_line);
  bool queued_with_break = (shell_function == cmd_power)
                           && ((shell_queued_flags & CMD_BREAK_SWEEP) != 0)
                           && ((operation_requested & OP_CONSOLE) != 0)
                           && (current_props._power == 0);
  g_wfi_calls = 0;
  thread1_loop_step();
  bool power_ran_without_sweep = (shell_function == NULL) && (current_props._power == 2) && (g_wfi_calls == 0);

  begin_case("paused_export_gate_and_power_breaks_sweep", "5e425ac");
  printf("      \"state_after_paused_rf_reinit\": \"%s\",\n", recovery_name(state_paused));
  printf("      \"existing_ch0_freq_export\": \"%s\",\n", export_name(ch0_exp));
  printf("      \"missing_ch1_s2p_blocked\": %s,\n", s2p_missing_ch_blocked ? "true" : "false");
  printf("      \"time_domain_s1p_blocked\": %s,\n", td_s1p_blocked ? "true" : "false");
  printf("      \"zero_sd_io_and_dma_wakes\": %s,\n", no_sd_or_dma ? "true" : "false");
  printf("      \"power_queued_with_cmd_break_sweep\": %s,\n", queued_with_break ? "true" : "false");
  printf("      \"power_executed_before_sweep_zero_wfi\": %s\n", power_ran_without_sweep ? "true" : "false");
  end_case();
}

int main(void) {
  printf("{\n");
  printf("  \"schema\": \"nanovna-h4-recovery-oracle/1\",\n");
  printf("  \"suite\": \"rf_dma_recovery_f303\",\n");
  printf("  \"c_commit\": \"4837afc9748ef1850fb997988d2f70001d916ee9\",\n");
  printf("  \"target\": \"NANOVNA_F303\",\n");
  printf("  \"constants\": {\n");
  printf("    \"sweep_points_max\": %u,\n", (unsigned)SWEEP_POINTS_MAX);
  printf("    \"points_count_default\": %u,\n", (unsigned)POINTS_COUNT_DEFAULT);
  printf("    \"audio_adc_freq_hz\": %u,\n", (unsigned)AUDIO_ADC_FREQ);
  printf("    \"audio_samples_count\": %u,\n", (unsigned)AUDIO_SAMPLES_COUNT);
  printf("    \"ch_cfg_st_frequency_hz\": %u,\n", (unsigned)CH_CFG_ST_FREQUENCY);
  printf("    \"dsp_buffer_ticks\": %u,\n", (unsigned)DSP_BUFFER_TICKS);
  printf("    \"dsp_timeout_margin_ticks\": %u,\n", (unsigned)MS2ST(20));
  printf("    \"delay_sweep_start_ticks\": %u,\n", (unsigned)DELAY_SWEEP_START);
  printf("    \"delay_bandchange_ticks\": %u,\n", (unsigned)DELAY_BANDCHANGE);
  printf("    \"delay_channel_change_ticks\": %u,\n", (unsigned)DELAY_CHANNEL_CHANGE);
  printf("    \"codec_post_reset_ticks\": %u,\n", (unsigned)(MS2ST(1) + 1u));
  printf("    \"codec_startup_sleep_ms\": 200,\n");
  printf("    \"rf_retry_sleep_ms\": 10,\n");
  printf("    \"dma_wait_sleep_ms\": 1,\n");
  printf("    \"stm32_i2c_init_t\": \"0x%08x\",\n", (unsigned)STM32_I2C_INIT_T);
  printf("    \"stm32_i2c_timingr\": \"0x%08x\"\n", (unsigned)STM32_I2C_TIMINGR);
  printf("  },\n");
  printf("  \"cases\": [\n");

  case_dma_stall_import(0);
  case_dma_stall_import(1);
  case_dma_stall_import(2);
  case_valid_s2p_while_dma_stopped(false);
  case_valid_s2p_while_dma_stopped(true);
  case_rf_i2c_coordinated_recovery();
  case_rf_i2c_paused_generator_replay();
  case_rf_i2c_mid_sweep_and_cal_fault();
  case_paused_export_and_power_break();

  printf("\n  ]\n}\n");
  return 0;
}
