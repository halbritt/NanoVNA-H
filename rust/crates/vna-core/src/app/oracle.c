/* Author oracle for the application state: the C setters of main.c, compiled for the
 * host with stubbed hardware, driven by a script on stdin. One digest line per
 * operation goes to stdout. The stub set follows tests/host/test_wi2_scan_cal_grid.c. */
#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define main firmware_main
#include "common.c"
#include "nanovna.h"
static config_t oracle_flash_config;
static uint8_t oracle_flash_area[SAVEAREA_MAX * SAVE_PROP_CONFIG_SIZE];
#undef SAVE_CONFIG_ADDR
#undef SAVE_PROP_CONFIG_ADDR
#define SAVE_CONFIG_ADDR ((uintptr_t)&oracle_flash_config)
#define SAVE_PROP_CONFIG_ADDR ((uintptr_t)oracle_flash_area)
#include "data_storage.c"
#ifdef ORACLE_SETTINGS
/* The settings oracle takes the marker frequencies of a recalled image as the
 * frequencies before the next update of the marker indexes. */
static void sync_shadow(void);
static int oracle_recall(uint32_t id) {
  int result = caldata_recall(id);
  sync_shadow();
  return result;
}
#define caldata_recall(id) oracle_recall(id)
#endif
#ifdef ORACLE_SWEEP
/* The sweep oracle records the LED writes of main.c:1296 and 1378. */
#undef palClearPad
#undef palSetPad
static void oracle_pad(int level);
#define palClearPad(port, bit) oracle_pad(0)
#define palSetPad(port, bit) oracle_pad(1)
#endif
#include "main.c"
#undef main

systime_t host_systime = 0;
GPIO_TypeDef host_gpioc;
RTC_TypeDef host_rtc;
const USBConfig usbcfg = {0};
USBDriver USBD1 = {0};
SerialUSBConfig serusbcfg = {&USBD1};
SerialUSBDriver SDU1 = {0, &serusbcfg, 0, 0};
SerialUSBDriver SD1 = {0, &serusbcfg, 0, 0};
pixel_t spi_buffer[SPI_BUFFER_SIZE];
uint8_t touch_cal_status = 0;
uint16_t adc_vbat_value = 4000;
uint8_t operation_requested = 0;

/* Observed plot effects. */
static uint16_t redraw_request;
static unsigned grid_calls;
static freq_t grid_start, grid_stop;
static uint16_t erased[64];
static unsigned erased_count;
static unsigned power_calls;
static unsigned power_value;
/* A marker whose position on the new grid lies within 0.001 of a rounding
 * boundary: the float operation order can decide its index. */
static freq_t shadow_frequency[MARKERS_MAX];
static bool fragile[MARKERS_MAX];

static void sync_shadow(void) {
  for (int m = 0; m < MARKERS_MAX; m++) shadow_frequency[m] = markers[m].frequency;
}

#ifdef ORACLE_SETTINGS
/* The settings oracle records the calls of the plot in their order. */
static char events[160];
static unsigned event_count;
static void plot_event(char kind) {
  if (event_count + 1 >= sizeof events) exit(3);
  events[event_count++] = kind;
}
#else
#define plot_event(kind) ((void)0)
#endif

void update_grid(freq_t start, freq_t stop) {
  plot_event('g');
  grid_calls++;
  grid_start = start;
  grid_stop = stop;
  for (int m = 0; m < MARKERS_MAX; m++) {
    freq_t f = shadow_frequency[m];
    if (f == 0 || f <= start || f >= stop) continue;
    double x = (double)(f - start) * (double)(sweep_points - 1) / (double)(stop - start) + 0.5;
    double fraction = x - floor(x);
    if (fraction < 1e-3 || fraction > 1.0 - 1e-3) fragile[m] = true;
  }
  sync_shadow();
}
void request_to_redraw(uint16_t mask) { redraw_request |= mask; }
void request_to_draw_marker(uint16_t idx) {
  plot_event('e');
  if (erased_count < ARRAY_COUNT(erased)) erased[erased_count++] = idx;
}
void si5351_set_power(uint8_t d) {
  power_calls++;
  power_value = d;
}

/* Default reference position and scale of each trace type, plot.c:770-801. */
#define TI(refpos, scale) {"", "", "", "", refpos, scale, NULL}
const trace_info_t trace_info_list[MAX_TRACE_TYPE] = {
  [TRC_LOGMAG] = TI(NGRIDY - 1, 10.0f), [TRC_PHASE] = TI(NGRIDY / 2, 90.0f),
  [TRC_DELAY] = TI(NGRIDY / 2, 1e-9f),  [TRC_SMITH] = TI(0, 1.00f),
  [TRC_POLAR] = TI(0, 1.00f),           [TRC_LINEAR] = TI(0, 0.125f),
  [TRC_SWR] = TI(0, 0.25f),             [TRC_REAL] = TI(NGRIDY / 2, 0.25f),
  [TRC_IMAG] = TI(NGRIDY / 2, 0.25f),   [TRC_R] = TI(0, 100.0f),
  [TRC_X] = TI(NGRIDY / 2, 100.0f),     [TRC_Z] = TI(0, 50.0f),
  [TRC_ZPHASE] = TI(NGRIDY / 2, 90.0f), [TRC_G] = TI(0, 0.01f),
  [TRC_B] = TI(NGRIDY / 2, 0.01f),      [TRC_Y] = TI(0, 0.02f),
  [TRC_Rp] = TI(0, 100.0f),             [TRC_Xp] = TI(NGRIDY / 2, 100.0f),
  [TRC_Cs] = TI(NGRIDY / 2, 1e-8f),     [TRC_Ls] = TI(NGRIDY / 2, 1e-8f),
  [TRC_Cp] = TI(NGRIDY / 2, 1e-8f),     [TRC_Lp] = TI(NGRIDY / 2, 1e-8f),
  [TRC_Q] = TI(0, 10.0f),               [TRC_Rser] = TI(NGRIDY / 2, 100.0f),
  [TRC_Xser] = TI(NGRIDY / 2, 100.0f),  [TRC_Zser] = TI(NGRIDY / 2, 100.0f),
  [TRC_Rsh] = TI(NGRIDY / 2, 100.0f),   [TRC_Xsh] = TI(NGRIDY / 2, 100.0f),
  [TRC_Zsh] = TI(NGRIDY / 2, 100.0f),   [TRC_Qs21] = TI(0, 10.0f),
};

int chvprintf(BaseSequentialStream *chp, const char *fmt, va_list ap) { (void)chp; (void)fmt; (void)ap; return 0; }
int chsnprintf(char *str, size_t size, const char *fmt, ...) {
  va_list ap;
  va_start(ap, fmt);
  int n = vsnprintf(str, size, fmt, ap);
  va_end(ap);
  return n;
}
void vna_math_init(void) {}
void adc_init(void) {}
int16_t adc_vbat_read(void) { return 4000; }
void i2c_start(void) {}
void i2c_set_timings(uint32_t t) { (void)t; }
void initI2S(void *b, uint16_t c) { (void)b; (void)c; }
void initTimers(void) {}
void initPal(void) {}
void extStart(void) {}
void ext_channel_enable(uint16_t c, uint16_t m) { (void)c; (void)m; }
void rtc_init(void) {}
void rtc_set_time(uint32_t dr, uint32_t tr) { (void)dr; (void)tr; }
uint32_t rtc_get_tr_bin(void) { return 0; }
uint32_t rtc_get_dr_bin(void) { return 0; }
void rtc_set_cal(float ppm) { (void)ppm; }
float rtc_get_cal(void) { return 0.0f; }
void palSetPadMode(GPIO_TypeDef *p, int b, uint32_t m) { (void)p; (void)b; (void)m; }
void palSetPadGroupMode(GPIO_TypeDef *p, uint32_t mask, uint32_t m) { (void)p; (void)mask; (void)m; }
void lcd_init(void) {}
void lcd_set_flip(bool f) { (void)f; }
#ifndef ORACLE_SWEEP
void lcd_set_background(uint16_t c) { (void)c; }
void lcd_fill(int x, int y, int w, int h) { (void)x; (void)y; (void)w; (void)h; }
#endif
void lcd_setBrightness(uint16_t b) { (void)b; }
void ui_init(void) {}
#ifndef ORACLE_SWEEP
void ui_process(void) {}
#endif
void ui_enter_dfu(void) {}
void ui_touch_draw_test(void) {}
void touch_start_watchdog(void) {}
void touch_wait_release(void) {}
void plot_init(void) {}
#ifndef ORACLE_SWEEP
void draw_all(void) {}
void request_battery_redraw(void) {}
#endif
#ifdef ORACLE_SETTINGS
/* plot.c:1158, with a count in place of the write of data_update. */
static unsigned measure_updates;
void plot_set_measure_mode(uint8_t mode) {
  plot_event('m');
  if (mode >= MEASURE_END) return;
  current_props._measure = mode;
  measure_updates++;
  request_to_redraw(REDRAW_AREA);
}
#else
void plot_set_measure_mode(uint8_t m) { (void)m; }
#endif
void si5351_init(void) {}
void si5351_disable_output(void) {}
void si5351_enable_output(void) {}
void si5351_set_frequency_offset(int32_t o) { (void)o; }
#ifndef ORACLE_SWEEP
int si5351_set_frequency(uint32_t f, uint8_t d) { (void)f; (void)d; return 0; }
#endif
void si5351_set_band_mode(uint16_t t) { (void)t; }
void si5351_bulk_write(const uint8_t *b, int l) { (void)b; (void)l; }
bool si5351_bulk_read(uint8_t r, uint8_t *b, int l) { (void)r; (void)b; (void)l; return false; }
void si5351_set_timing(int i, int v) { (void)i; (void)v; }
void si5351_update_band_config(int idx, uint32_t p, uint32_t v) { (void)idx; (void)p; (void)v; }
void si5351_set_tcxo(uint32_t x) { (void)x; }
uint32_t si5351_get_frequency(void) { return 0; }
void tlv320aic3204_init(void) {}
#ifndef ORACLE_SWEEP
uint32_t si5351_get_harmonic_lvl(uint32_t f) { (void)f; return 0; }
void tlv320aic3204_select(uint8_t ch) { (void)ch; }
#endif
void tlv320aic3204_set_gain(uint8_t lg, uint8_t rg) { (void)lg; (void)rg; }
void tlv320aic3204_write_reg(uint8_t p, uint8_t r, uint8_t v) { (void)p; (void)r; (void)v; }
#ifndef ORACLE_SWEEP
void dsp_process(audio_sample_t *s, size_t l) { (void)s; (void)l; }
void reset_dsp_accumerator(void) {}
void calculate_gamma(float *gamma) { gamma[0] = gamma[1] = 0.0f; }
#endif
void fetch_amplitude(float *gamma) { calculate_gamma(gamma); }
void fetch_amplitude_ref(float *gamma) { calculate_gamma(gamma); }
void set_bandwidth_config(uint16_t bw) { (void)bw; }
int flash_erase_pages(uint32_t addr, uint32_t sz) { (void)addr; (void)sz; return 0; }
int flash_program_half_word_buffer(uint16_t *dst, uint16_t *data, uint16_t size) { memcpy(dst, data, size); return 0; }
#ifdef ORACLE_SWEEP
/* The sweep runs the C math. ORACLE_MATH is the baseline's vna_math.c with the
 * bit-reversal table corrected, which the test writes (docs/rust-port/COMPAT.md,
 * "F072 time-domain FFT"): the host build uses that table for both boards. */
#include ORACLE_MATH
#else
void vna_fft(float *data, int len, int dir) { (void)data; (void)len; (void)dir; }
void vna_sincosf(float angle, float *s, float *c) { (void)angle; *s = 0.0f; *c = 1.0f; }
float vna_expf(float x) { return expf(x); }
float vna_logf(float x) { return logf(x); }
float vna_atan2f(float y, float x) { return atan2f(y, x); }
float vna_modff(float x, float *iptr) { return modff(x, iptr); }
float vna_cbrtf(float x) { return cbrtf(x); }
void fft(float array[][2], const uint8_t dir) { (void)array; (void)dir; }
#endif
uint16_t plot_get_measure_channels(void) { return 0; }
void shell_restore_console(void) {}
#ifndef ORACLE_SWEEP
void host_wfi_hook(void) { if (wait_count) wait_count = 0; }
#endif
extern inline freq_t get_sweep_frequency(uint16_t type);
extern inline uint32_t get_backup_data32(uint16_t id);
extern inline void set_backup_data32(uint16_t id, uint32_t data);
void lcd_clear_screen(void) {}
void lcd_read_memory(int x, int y, int w, int h, uint16_t *out) { (void)x; (void)y; (void)w; (void)h; (void)out; }
const char *get_trace_typename(int t, int f) { (void)t; (void)f; return ""; }
void apply_VNA_mode(uint16_t idx, vna_mode_ops op) { (void)idx; (void)op; }
void ui_touch_cal_exec(void) {}
void ui_message_box(const char *h, const char *t, uint32_t d) { (void)h; (void)t; (void)d; }
void remote_touch_set(uint16_t s, int16_t x, int16_t y) { (void)s; (void)x; (void)y; }
DSTATUS disk_initialize(BYTE pdrv) { (void)pdrv; return 0; }
FRESULT f_mount(FATFS *fs, const TCHAR *path, BYTE opt) { (void)fs; (void)path; (void)opt; return FR_OK; }
FRESULT f_open(FIL *fp, const TCHAR *path, BYTE mode) { (void)fp; (void)path; (void)mode; return FR_NO_FILE; }
FRESULT f_read(FIL *fp, void *buff, UINT btr, UINT *br) { (void)fp; (void)buff; (void)btr; if (br) *br = 0; return FR_OK; }
FRESULT f_close(FIL *fp) { (void)fp; return FR_OK; }
FRESULT f_opendir(DIR *dp, const TCHAR *path) { (void)dp; (void)path; return FR_NO_PATH; }
FRESULT f_closedir(DIR *dp) { (void)dp; return FR_OK; }
FRESULT f_findnext(DIR *dp, FILINFO *fno) { (void)dp; (void)fno; return FR_NO_FILE; }
FRESULT f_unlink(const TCHAR *path) { (void)path; return FR_OK; }

static uint32_t bits(float value) {
  uint32_t word;
  memcpy(&word, &value, sizeof word);
  return word;
}

static float real(uint32_t word) {
  float value;
  memcpy(&value, &word, sizeof value);
  return value;
}

static void digest(long result) {
  printf("%u %u %u %u %u %u %d %d %d %u %u %u %u %u %u %u %u %u %u",
         frequency0, frequency1, sweep_points, props_mode, var_freq, cal_status,
         current_trace, active_marker, previous_marker, sweep_mode, capture_flags,
         p_sweep, (sweep_mode & SWEEP_SCAN_GRID) ? pre_scan_sweep_points : sweep_points,
         redraw_request, config._bandwidth,
         current_props._power, smooth_factor, measurement_io_active, direct_command_active);
  for (int t = 0; t < TRACES_MAX; t++)
    printf(" T%u,%u,%u,%u,%08x,%08x", trace[t].enabled, trace[t].type, trace[t].channel,
           trace[t].smith_format, bits(trace[t].scale), bits(trace[t].refpos));
  for (int m = 0; m < MARKERS_MAX; m++)
    printf(" M%u,%u,%u%s", markers[m].enabled, markers[m].index, markers[m].frequency,
           fragile[m] ? "?" : "");
  printf(" D%08x,%08x,%08x,%08x", bits(electrical_delayS11), bits(electrical_delayS21),
         bits(s21_offset), bits(get_electrical_delay()));
  printf(" G%u,%u,%u E", grid_calls, grid_start, grid_stop);
  for (unsigned i = 0; i < erased_count; i++) printf("%s%u", i ? "," : "", erased[i]);
  printf(" F%u,%u,%u,%u", getFrequency(0), getFrequency(sweep_points / 2),
         getFrequency(sweep_points - 1), getFrequencyStep());
  printf(" C%u,%u,%u,%u P%u,%u X%08x R%ld\n", get_sweep_frequency(ST_CENTER),
         get_sweep_frequency(ST_SPAN), cal_power, sweep_capture_is_frozen(),
         power_calls, power_value, current_props.magic, result);
}

/* One setter of the application state. Returns false for an unknown name. */
static bool state_op(const char *name, unsigned long a, unsigned long b, unsigned long c,
                     long *value) {
    long result = 0;
    if (!strcmp(name, "boot")) { load_default_properties(); update_frequencies(); }
    else if (!strcmp(name, "defaults")) load_default_properties();
    else if (!strcmp(name, "update")) update_frequencies();
    else if (!strcmp(name, "freq")) set_sweep_frequency((uint16_t)a, (freq_t)b);
    else if (!strcmp(name, "reset")) reset_sweep_frequency();
    else if (!strcmp(name, "points")) set_sweep_points((uint16_t)a);
    else if (!strcmp(name, "bw")) { set_bandwidth((uint16_t)a); result = get_bandwidth_frequency(config._bandwidth); }
    else if (!strcmp(name, "power")) set_power((uint8_t)a);
    else if (!strcmp(name, "ttype")) set_trace_type((int)a, (int)b, (int)c);
    else if (!strcmp(name, "tch")) set_trace_channel((int)a, (int)b);
    else if (!strcmp(name, "tscale")) set_trace_scale((int)a, real((uint32_t)b));
    else if (!strcmp(name, "tref")) set_trace_refpos((int)a, real((uint32_t)b));
    else if (!strcmp(name, "ten")) set_trace_enable((int)a, b != 0);
    else if (!strcmp(name, "tact")) set_active_trace((int)(int8_t)a);
    else if (!strcmp(name, "marker")) set_marker_index((int)(int8_t)a, (int)(int32_t)(uint32_t)b);
    else if (!strcmp(name, "mfreq")) { markers[a].frequency = (freq_t)b; result = get_marker_frequency((int)a); }
    else if (!strcmp(name, "edelay")) set_electrical_delay((int)a, real((uint32_t)b));
    else if (!strcmp(name, "s21")) set_s21_offset(real((uint32_t)a));
    else if (!strcmp(name, "smooth")) { set_smooth_factor((uint8_t)a); result = get_smooth_factor(); }
    else if (!strcmp(name, "pause")) pause_sweep();
    else if (!strcmp(name, "resume")) resume_sweep();
    else if (!strcmp(name, "toggle")) toggle_sweep();
    else if (!strcmp(name, "restore")) result = restore_sweep_grid();
    else if (!strcmp(name, "scan")) {
      char start[16], stop[16], points[16], mask[] = "0";
      char *argv[] = {start, stop, points, mask};
      snprintf(start, sizeof start, "%lu", a);
      snprintf(stop, sizeof stop, "%lu", b);
      snprintf(points, sizeof points, "%lu", c);
      cmd_scan(4, argv);
    }
    else if (!strcmp(name, "import")) mark_imported_sweep();
    else if (!strcmp(name, "invalidate")) invalidate_sweep_capture();
    else if (!strcmp(name, "calgrid")) { cal_frequency0 = (freq_t)a; cal_frequency1 = (freq_t)b; cal_sweep_points = (uint16_t)c; }
    else if (!strcmp(name, "need")) result = needInterpolate((freq_t)a, (freq_t)b, (uint16_t)c);
    else if (!strcmp(name, "mio")) { if (a) result = try_begin_measurement_io(); else end_measurement_io(); }
    else if (!strcmp(name, "direct")) direct_command_active = a != 0;
    else if (!strcmp(name, "vfreq")) result = getFrequency((uint16_t)a);
    else if (!strcmp(name, "mfget")) result = get_marker_frequency((int)(int32_t)(uint32_t)a);
    else return false;
    *value = result;
    return true;
}

#if !defined(ORACLE_SWEEP) && !defined(ORACLE_SETTINGS) && !defined(ORACLE_MIGRATION)
int main(void) {
  char name[16];
  unsigned long a, b, c;
  while (scanf("%15s %lu %lu %lu", name, &a, &b, &c) == 4) {
    long result = 0;
    redraw_request = 0;
    erased_count = 0;
    memset(fragile, 0, sizeof fragile);
    sync_shadow();
    if (!state_op(name, a, b, c, &result)) return 2;
    digest(result);
  }
  return 0;
}
#endif
