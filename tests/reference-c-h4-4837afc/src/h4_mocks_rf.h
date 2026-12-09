/* RF I2C bus recorder, OSAL sleep/tick logger, DMA/WFI and math stubs for H4 4837afc. */
#ifndef H4_ORACLE_MOCKS_RF_H
#define H4_ORACLE_MOCKS_RF_H

/* I2C & RF recorder */
static uint8_t  g_si_regs[256];
static int      g_si_i2c_txns = 0;
static int      g_fail_addr = -1;
static int      g_nack_channel = -1; /* 0 = CH0 (conf_data_ch3_select), 1 = CH1 (conf_data_ch1_select) */
static unsigned g_failed_writes = 0, g_codec_writes = 0, g_timing_changes = 0;
static uint32_t g_timings_log[16];
static uint8_t  g_codec_page = 0;
static bool     g_codec_reset_pending = false;
static systime_t g_codec_reset_time = 0;
static systime_t g_codec_reset_elapsed_ticks = 0;
static uint8_t  g_current_chan = 0;

/* Sleep & DMA recorder */
static uint32_t g_sleep_ms_log[32];
static unsigned g_sleep_ms_count = 0;
static unsigned g_sleep_ticks_log[32];
static unsigned g_sleep_ticks_count = 0;
static unsigned g_wfi_calls = 0;

static bool g_inject_sample = false, g_deliver_dma = false;
static float g_mock_s11[2] = {0.25f, -0.5f};
static float g_mock_s21[2] = {0.125f, 0.375f};
static int g_sweep_sample_calls = 0;
static int g_stall_after_samples = -1;
static unsigned g_stall_wakes = 0;
static int g_fft_calls = 0;

static void reset_rf_log(void) {
  g_si_i2c_txns = 0;
  g_failed_writes = g_codec_writes = g_timing_changes = 0;
  g_codec_reset_elapsed_ticks = 0;
}
static void reset_sleep_log(void) {
  g_sleep_ms_count = g_sleep_ticks_count = 0;
}

void i2c_set_timings(uint32_t t) {
  if (g_timing_changes < ARRAY_COUNT(g_timings_log)) g_timings_log[g_timing_changes] = t;
  g_timing_changes++;
}
void i2c_start(void) {}
bool i2c_transfer(uint8_t addr, const uint8_t *wdata, size_t wsize) {
  if ((int)addr == g_fail_addr) { ++g_failed_writes; return false; }
  if (addr == AIC3204_ADDR && wsize >= 2) {
    /* Detect real tlv320aic3204_select() channel writes (page 1, reg 0x37). */
    if (g_codec_page == 1 && wdata[0] == 0x37 && wsize == 5) {
      uint8_t ch = (wdata[1] == REG_37_IN1R_TO_RIGHT_P_10k) ? 1u : 0u;
      if ((int)ch == g_nack_channel) { ++g_failed_writes; return false; }
      g_current_chan = ch;
    }
    ++g_codec_writes;
    if (g_codec_reset_pending) {
      g_codec_reset_elapsed_ticks = (systime_t)(host_systime - g_codec_reset_time);
      CHECK(g_codec_reset_elapsed_ticks >= MS2ST(1));
      g_codec_reset_pending = false;
    }
    if (wdata[0] == 0) g_codec_page = wdata[1];
    if (g_codec_page == 0 && wdata[0] == 1 && wdata[1] == 1) {
      g_codec_reset_pending = true;
      g_codec_reset_time = host_systime;
    }
  }
  if (addr == SI5351_I2C_ADDR && wsize >= 2) {
    uint8_t reg = wdata[0];
    g_si_i2c_txns++;
    for (size_t i = 1; i < wsize; i++) g_si_regs[(uint8_t)(reg + i - 1)] = wdata[i];
  }
  return true;
}

void chThdSleepMilliseconds(uint32_t ms) {
  if (g_sleep_ms_count < ARRAY_COUNT(g_sleep_ms_log)) g_sleep_ms_log[g_sleep_ms_count] = ms;
  g_sleep_ms_count++;
  host_systime += MS2ST(ms);
}
void chThdSleepMicroseconds(uint32_t us) { host_systime += US2ST(us); }
void osalSysLock(void) {}
void osalSysUnlock(void) {}
void osalThreadDequeueNextI(threads_queue_t *tqp, msg_t msg) { (void)tqp; (void)msg; }
msg_t osalThreadEnqueueTimeoutS(threads_queue_t *tqp, systime_t time) { (void)tqp; (void)time; return MSG_OK; }
void osalOsRescheduleS(void) {}

void host_sleep_ticks_hook(systime_t ticks) {
  if (g_sleep_ticks_count < ARRAY_COUNT(g_sleep_ticks_log)) g_sleep_ticks_log[g_sleep_ticks_count] = ticks;
  g_sleep_ticks_count++;
}

void host_wfi_hook(void) {
  g_wfi_calls++;
  if (wait_count) {
    CHECK(!g_import_file_open);
    if (g_browser_fixture) CHECK(measurement_io_active);
    if (g_stall_after_samples >= 0 && g_sweep_sample_calls >= g_stall_after_samples) {
      CHECK(++g_stall_wakes < 4000);
      return;
    }
    if (g_deliver_dma) {
      i2s_lld_serve_rx_interrupt(STM32_DMA_ISR_HTIF);
      if (wait_count != 0) return;
    }
    if (g_inject_sample) {
      g_sweep_sample_calls++;
      const float *src = (g_current_chan == 0) ? g_mock_s11 : g_mock_s21;
      acc_ref_s = 0.0f;
      acc_ref_c = 1e6f;
      acc_samp_c = src[0] * 1e6f;
      acc_samp_s = src[1] * 1e6f;
    }
    wait_count = 0;
  }
}

/* Board & math stubs */
void palSetPadMode(GPIO_TypeDef *p, int b, uint32_t m) { (void)p; (void)b; (void)m; }
void startTimer(TIM_TypeDef *t, uint32_t p) { (void)t; (void)p; }
void initI2S(void *b, uint16_t c) { (void)b; (void)c; }
void initPal(void) {}
void initTimers(void) {}
void extStart(void) {}
void ext_channel_enable(uint16_t c, uint16_t m) { (void)c; (void)m; }
void adc_init(void) {}
void dac_init(void) {}
void dac_setvalue_ch2(uint16_t v) { (void)v; }
uint16_t adc_single_read(uint32_t ch) { (void)ch; return 0; }
void adc_start_analog_watchdog(void) {}
void adc_stop_analog_watchdog(void) {}
int16_t adc_vbat_read(void) { return 4000; }
void rtc_init(void) {}
uint32_t rtc_get_FAT(void) { return 0; }
float rtc_get_cal(void) { return 0.0f; }
void rtc_set_cal(float ppm) { (void)ppm; }
uint32_t rtc_get_tr_bin(void) { return 0; }
uint32_t rtc_get_dr_bin(void) { return 0; }
void rtc_set_time(uint32_t dr, uint32_t tr) { (void)dr; (void)tr; }
int flash_erase_pages(uint32_t addr, uint32_t sz) { (void)addr; (void)sz; return 0; }
int flash_program_half_word_buffer(uint16_t *d, uint16_t *s, uint16_t sz) { g_flash_writes++; memcpy(d, s, sz); return 0; }
void vna_fft(float *d, int l, int dir) { (void)d; (void)l; (void)dir; }
void vna_sincosf(float a, float *s, float *c) { float r = a * 6.283185307179586f; *s = sinf(r); *c = cosf(r); }
float vna_expf(float x) { return expf(x); }
float vna_logf(float x) { return logf(x); }
float vna_log10f_x_10(float x) { return 10.0f * log10f(x); }
float vna_atan2f_deg(float y, float x) { return atan2f(y, x) * (180.0f / 3.14159265358979323846f); }
float vna_sqrtf(float x) { return sqrtf(x); }
float vna_cbrtf(float x) { return cbrtf(x); }
void fft(float array[][2], const uint8_t dir) {
  (void)dir; g_fft_calls++;
  for (int i = 0; i < FFT_SIZE; i++) { array[i][0] = 9.0f; array[i][1] = -9.0f; }
}

static void reset_host_state(void) {
  memset(&g_host_flash_config, 0xff, sizeof(g_host_flash_config));
  memset(g_host_flash_props, 0xff, sizeof(g_host_flash_props));
  memset(measured, 0, sizeof(measured));
  memset(g_si_regs, 0, sizeof(g_si_regs));
  load_default_properties();
  config._vna_mode = 0;
  config._bandwidth = BANDWIDTH_1000;
  config._harmonic_freq_threshold = FREQUENCY_THRESHOLD;
  config._band_mode = 0;
  cal_status = 0;
  lastsaveid = NO_SAVE_SLOT;
  sweep_points = 21u;
  frequency0 = 1000000u;
  frequency1 = 21000000u;
  capture_flags = 0;
  p_sweep = 0;
  sweep_mode = 0;
  recovery_grid = RECOVERY_IDLE;
  recovery_dma_ready = false;
  rf_i2c_failed = false;
  measurement_io_active = false;
  shell_function = NULL;
  shell_queued_flags = 0;
  operation_requested = OP_NONE;
  keyboard_temp = 0;
  ui_mode = UI_NORMAL;
  g_fail_addr = g_nack_channel = -1;
  g_codec_page = 1;
  g_codec_reset_pending = false;
  g_current_chan = 0;
  g_inject_sample = g_deliver_dma = false;
  g_stall_after_samples = -1;
  g_stall_wakes = 0;
  g_sweep_sample_calls = 0;
  g_fft_calls = 0;
  g_flash_writes = 0;
  g_wfi_calls = 0;
  g_mock_s11[0] = 0.25f; g_mock_s11[1] = -0.5f;
  g_mock_s21[0] = 0.125f; g_mock_s21[1] = 0.375f;
  si5351_reset_cache();
  si5351_set_band_mode(config._band_mode);
  requested_freq = XTALFREQ;
  reset_rf_log();
  reset_sleep_log();
  reset_dsp_accumerator();
  wait_count = 0;
  reset_shell();
  reset_lcd_capture();
  reset_sd_mock();
  set_area_size(AREA_WIDTH_NORMAL, AREA_HEIGHT_NORMAL);
  for (int m = 0; m < MARKERS_MAX; m++) markers[m].enabled = false;
  update_frequencies();
}

static size_t build_snp_text(char *dst, size_t cap, int pts, bool is_s2p) {
  size_t pos = (size_t)snprintf(dst, cap, "# Hz S RI R 50\n");
  for (int i = 0; i < pts; i++) {
    uint32_t f = 1000000u + (uint32_t)i * 1000000u;
    if (is_s2p)
      pos += (size_t)snprintf(dst + pos, cap - pos, "%u 0.1 -0.2 0.3 -0.4 0.0 0.0 0.0 0.0\n", f);
    else
      pos += (size_t)snprintf(dst + pos, cap - pos, "%u 0.1 -0.2\n", f);
  }
  return pos;
}

static void open_import(uint8_t fmt, const char *fname) {
  keypad_mode = fmt;
  file_count = 1;
  browser_mode = 0;
  g_browser_fixture = fname;
  browser_open_file(0);
  CHECK(!measurement_io_active && !g_import_file_open);
  g_browser_fixture = NULL;
  ui_mode = UI_NORMAL;
}

static void run_queued_command(char *line) {
  reset_shell();
  VNAShell_executeLine(line);
  CHECK(shell_function != NULL);
  thread1_loop_step();
  CHECK(shell_function == NULL);
}

#endif
