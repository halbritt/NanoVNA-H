// Host oracle for vna_core::ui, built by tests/t08c_menu.rs from the pinned C
// sources (the baseline cb6427c, never the working tree).
//
// ui.c compiles for the host with the firmware files it calls and with the
// host stubs of tests/host.
//
// Without an argument the program prints the tables of the compiled C: every
// menu item, the walk of `menu_next_item` over each menu, the keypad tables
// and the plot texts that the UI shows.
//
// With the argument `events` it runs a script from standard input against
// ui.c and prints a record: every display call, every wait, every call from
// ui.c into another module, and the UI and application state after each
// event. tests/t08c_events.rs runs the same script against vna_core::ui and
// compares the records line by line.
//
// Where ui.c calls a module that vna_core::ui reaches through `ui::Host`, a
// macro below replaces the call with a recording stand-in; the Rust test host
// has the same stand-in. The functions of main.c that `AppState` ports run
// for real on both sides, and the state lines compare their effect.
//
// Hardware that neither mode reaches stays unresolved at link time (see the
// test for the flag).
#define HOST_CUSTOM_OSAL_HOOKS
#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "tests/host/stubs/hal.h"

// The stub names one board. The test gives the name of the board's own
// board.h of the pinned baseline.
#undef BOARD_NAME
#define BOARD_NAME T08C_BOARD_NAME

#define _base_sequential_stream_methods \
  size_t (*write)(void *, const uint8_t *, size_t); \
  size_t (*read)(void *, uint8_t *, size_t); \
  msg_t (*put)(void *, uint8_t); \
  msg_t (*get)(void *);

// What chprintf.c takes from the ChibiOS stream headers.
struct t08c_vmt { _base_sequential_stream_methods };
#define streamPut(ip, b) ((*(const struct t08c_vmt *const *)(ip))->put((ip), (b)))
typedef struct { const struct t08c_vmt *vmt; uint8_t *buffer; size_t size, eos, offset; } MemoryStream;
static void msObjectInit(MemoryStream *msp, uint8_t *buffer, size_t size, size_t eos);

#ifdef NANOVNA_F303
#undef STM32_I2C1_CLOCK
#endif

// `update_marker_index`, main.c:1700, is the one function of main.c that this
// program replaces. The firmware is built with -ffast-math, and the pinned
// compilers evaluate its index as (points - 1) * (1 / span) * (f - start) +
// 0.5 on both targets; `AppState::update_marker_index` follows that order
// (src/app/stimulus.rs gives the addresses in the two images). A host build
// keeps the order of the source, and the two orders differ where the index
// falls on a half: the default marker 1 goes to point 10 and not 9 when 101
// points become 51. The replacement below has the order of the firmware. The
// three macros rename the definition in main.c and send its one call here.
static void host_update_marker_index(uint32_t fstart, uint32_t fstop, uint16_t points);
#define T08C_UMI_freq_t t08c_source_update_marker_index(freq_t
#define T08C_UMI_start host_update_marker_index(start
#define update_marker_index(a, b, c) T08C_UMI_##a, b, c)

#define main firmware_main
#include "common.c"
#include "data_storage.c"
#include "main.c"
#undef update_marker_index

static void host_update_marker_index(uint32_t fstart, uint32_t fstop, uint16_t points) {
  float scale = (float)(points - 1) * (1.0f / (float)(fstop - fstart));
  for (int m = 0; m < MARKERS_MAX; m++) {
    uint32_t f = markers[m].frequency;
    int idx;
    if (f == 0) idx = markers[m].index;
    else if (f <= fstart) idx = 0;
    else if (f >= fstop) idx = points - 1;
    else {
      idx = (int)(scale * (float)(f - fstart) + 0.5f);
      if (idx < 0) idx = 0;
      else if (idx >= points) idx = points - 1;
    }
    set_marker_index(m, idx);
  }
}
#include "plot.c"
#include "chprintf.c"
#include "vna_math.c"

// -------- What ui.c takes from board.h and the STM32 headers --------
static GPIO_TypeDef host_gpioa, host_gpiob;
#define GPIOA (&host_gpioa)
#define GPIOB (&host_gpiob)
#define GPIOA_LEVER1 1
#define GPIOA_PUSH 2
#define GPIOA_LEVER2 3
#define GPIOA_XP 6
#define GPIOA_YP 7
#define GPIOB_XN 0
#define GPIOB_YN 1
#ifndef ADC_CHSELR_CHSEL6
#define ADC_CHSELR_CHSEL6 6
#define ADC_CHSELR_CHSEL7 7
#endif
#define TIM3 0
static struct { uint32_t BDCR; } host_rcc;
#define RCC (&host_rcc)
#define STM32_RTCSEL_MASK (3U << 8)
#define STM32_RTCSEL_LSE (1U << 8)
void boardDFUEnter(void);
uint32_t host_buttons;
void host_pin(int port, int pad, int op);
// A pin operation is a level, 0 or 1, or this bit and a PAL mode.
#define HOST_PIN_MODE (1 << 30)
#undef palReadPort
#undef palSetPadMode
#undef palSetPad
#undef palClearPad
#define palReadPort(port) (host_buttons)
#define palSetPadMode(port, pad, mode) host_pin((port) == GPIOA, (pad), HOST_PIN_MODE | (int)(mode))
#define palSetPad(port, pad) host_pin((port) == GPIOA, (pad), 1)
#define palClearPad(port, pad) host_pin((port) == GPIOA, (pad), 0)

// -------- Calls from ui.c into other modules: recorded, with a stand-in --------
static void host_log(const char *format, ...);
static void host_sleep(uint32_t ms);
static int host_plot_printf(char *buffer, int size, const char *format, ...);
static void host_claim(int flag);
static void host_area(int width, int height);
static void host_cal_collect(int standard);
static void host_cal_done(void);
static int host_save_slot(int slot);
static int host_save_config(void);
static const properties_t *host_get_properties(int slot);
static void host_serial_speed(uint32_t speed);
static void host_marker_search_dir(int from, int direction);
static void host_measure_mode(int mode);
static float host_group_delay(int index, const float *v);
static void host_toggle_stored(int index);
static float host_atof(const char *text);
static uint32_t host_atoui(const char *text);
static void host_rtc_set_cal(float ppm);
static int host_distance(int8_t t, uint16_t index, int16_t x, int16_t y);
static int host_nearest(int x, int y, int t);
static void host_redraw_marker(int marker);
static uint8_t host_stored, host_rtc_output;
static float host_rtc_cal;
enum { HOST_TRACE_TYPES = sizeof(trace_info_list) / sizeof(trace_info_list[0]) };
static trace_info_t host_trace_info[HOST_TRACE_TYPES];

#undef NVIC_SystemReset
#undef rtc_set_time
#define shell_ui_claim(flag) host_claim(flag)
#define set_area_size(w, h) host_area((w), (h))
#define request_to_draw_cells_behind_menu() host_log("cells_behind_menu")
#define cal_collect(standard) host_cal_collect(standard)
#define cal_done() host_cal_done()
#define cal_eterm_defaults() host_log("eterm_defaults")
#define load_properties(slot) host_log("load_properties %d", (int)(slot))
#define caldata_save(slot) host_save_slot(slot)
#define config_save() host_save_config()
#define clear_all_config_prop_data() host_log("clear_config")
#define get_properties(slot) host_get_properties(slot)
#define shell_update_speed(speed) host_serial_speed(speed)
#define shell_reset_console() host_log("reset_console")
#define ui_redraw_after_flip() host_log("redraw_after_flip")
#define marker_search() host_log("marker_search")
#define marker_search_dir(from, direction) host_marker_search_dir((from), (direction))
#define plot_set_measure_mode(mode) host_measure_mode(mode)
#define groupdelay_from_array(index, v) host_group_delay((index), (v))
#define getStoredTraces() host_stored
#define toogleStoredTrace(index) host_toggle_stored(index)
#define my_atof(text) host_atof(text)
#define my_atoui(text) host_atoui(text)
#define plot_printf host_plot_printf
#define trace_info_list host_trace_info
#define NVIC_SystemReset() host_log("system_reset")
#define rtc_clock_output_enabled() host_rtc_output
#define rtc_clock_output_toggle() (host_rtc_output ^= 1, host_log("rtc_toggle"))
#define rtc_set_time(dr, tr) host_log("rtc_set %08x %08x", (unsigned)(dr), (unsigned)(tr))
#define rtc_get_cal() host_rtc_cal
#define rtc_set_cal(ppm) host_rtc_set_cal(ppm)
#define distance_to_index(t, index, x, y) host_distance((t), (index), (x), (y))
#define search_nearest_index(x, y, t) host_nearest((x), (y), (t))
#define redraw_marker(marker) host_redraw_marker(marker)

// The SD card. `ui_save_file` (ui.c:2170) and vna_modules/vna_browser.c run
// as they are. Their file half is `vna_core::files` in the port, behind three
// methods of `ui::Host`, and has stand-ins here: FatFs (below, with a
// scripted card), the functions of main.c that only the file half calls, and
// the savers and loaders of ui.c:1509-2085.
static void host_release_sd(void);
static void host_end_io(void) {
  host_log("end_io");
  end_measurement_io();
}
static int host_capture, host_card_restore;
#define shell_ui_release_sd() host_release_sd()
#define end_measurement_io() host_end_io()
#define draw_all() host_log("draw_all")
// The viewer loop of `browser_open_file` (vna_browser.c:188) spins for 100 ms
// in `delayMilliseconds`; the port waits 100 ms in `Host::wait`.
#define delayMilliseconds(ms) host_sleep(ms)
#define prepare_touchstone_export(channels) ((void)(channels), (touchstone_capture_t)host_capture)
#define restore_domain_mode() ((void)0)
#define restore_after_cal_read_error(domain) ((void)(domain), host_card_restore != 0)
#define remeasure_import_grid(frozen) ((void)(frozen))
#define sweep_capture_is_frozen() false
// `file_opt` (ui.c:2140) names each saver and loader without an argument
// list, so it takes the stand-in declared here. A function macro of the same
// name gives the definition in ui.c, which has an argument list, another
// name.
#define T08C_SAVERS(X) X(save_snp) X(save_bmp) X(save_tiff) X(save_cal) X(save_bin)
#define T08C_LOADERS(X) X(load_snp) X(load_bmp) X(load_tiff) X(load_cal) X(load_cmd)
#define X(name) static FRESULT name(FIL *f, uint8_t format);
T08C_SAVERS(X)
#undef X
#define X(name) static const char *name(FIL *f, FILINFO *fno, uint8_t format);
T08C_LOADERS(X)
#undef X
#define save_snp(f, format) t08c_save_snp(f, format)
#define save_bmp(f, format) t08c_save_bmp(f, format)
#define save_tiff(f, format) t08c_save_tiff(f, format)
#define save_cal(f, format) t08c_save_cal(f, format)
#define save_bin(f, format) t08c_save_bin(f, format)
#define load_snp(f, fno, format) t08c_load_snp(f, fno, format)
#define load_bmp(f, fno, format) t08c_load_bmp(f, fno, format)
#define load_tiff(f, fno, format) t08c_load_tiff(f, fno, format)
#define load_cal(f, fno, format) t08c_load_cal(f, fno, format)
#define load_cmd(f, fno, format) t08c_load_cmd(f, fno, format)

// The spin loop of `touch_wait_release` (ui.c:517) has no sleep. The port
// waits `IDLE_WAIT`, 1 ms, on each pass after the first check, and so does
// this stand-in: it records that wait and moves the scripted time. The two
// macros give the definition in ui.c another name and send the calls here.
static int t08c_touch_check(void);
static void t08c_touch_wait_release(void);
static int host_in_wait_release, host_wait_checks;
static int host_touch_check(void) {
  if (host_in_wait_release && host_wait_checks++ > 0) host_sleep(1);
  return t08c_touch_check();
}
static void host_touch_wait_release(void) {
  int outer = host_in_wait_release, checks = host_wait_checks;
  host_in_wait_release = 1;
  host_wait_checks = 0;
  t08c_touch_wait_release();
  host_in_wait_release = outer;
  host_wait_checks = checks;
}
#define T08C_TC_void() t08c_touch_check(void)
#define T08C_TC_() host_touch_check()
#define touch_check(...) T08C_TC_##__VA_ARGS__()
#define T08C_TWR_void() t08c_touch_wait_release(void)
#define T08C_TWR_() host_touch_wait_release()
#define touch_wait_release(...) T08C_TWR_##__VA_ARGS__()

// Two more loops of ui.c spin: the outer loop of `ui_touch_draw_test`
// (ui.c:630) and the outer loop of `menu_brightness_acb` (ui.c:1441). Each
// pass begins with `btn_check`. The port waits `IDLE_WAIT` at the end of a
// pass, so here each `btn_check` of such a loop after the first one records
// that wait before it runs. The macros rename the three definitions in ui.c
// and send the calls to the stand-ins; the callback keeps its name in the
// menu table, where the wrapper stands for it.
static uint16_t t08c_btn_check(void);
static int host_spin, host_spin_checks;
static uint16_t host_btn_check(void) {
  if (host_spin && host_spin_checks++ > 0) host_sleep(1);
  return t08c_btn_check();
}
#define T08C_BC_void() t08c_btn_check(void)
#define T08C_BC_() host_btn_check()
#define btn_check(...) T08C_BC_##__VA_ARGS__()
void t08c_ui_touch_draw_test(void);
static void host_touch_draw_test(void) {
  int outer = host_spin, checks = host_spin_checks;
  host_spin = 1;
  host_spin_checks = 0;
  t08c_ui_touch_draw_test();
  host_spin = outer;
  host_spin_checks = checks;
}
#define T08C_TDT_void() t08c_ui_touch_draw_test(void)
#define T08C_TDT_() host_touch_draw_test()
#define ui_touch_draw_test(...) T08C_TDT_##__VA_ARGS__()
#define menu_brightness_acb(...) \
  t08c_brightness(__VA_ARGS__); \
  static void menu_brightness_acb(__VA_ARGS__) { \
    int outer = host_spin, checks = host_spin_checks; \
    host_spin = b == NULL; \
    host_spin_checks = 0; \
    t08c_brightness(data, b); \
    host_spin = outer; \
    host_spin_checks = checks; \
  } \
  static void t08c_brightness(__VA_ARGS__)

// The drag loop of `touch_pickup_marker` (ui.c:3936) spins while the marker
// moves. The port waits `IDLE_WAIT` after it has moved the marker; here the
// stand-in of `redraw_marker` records that wait while the drag runs.
static bool t08c_touch_pickup_marker(int touch_x, int touch_y);
static int host_in_drag;
static bool host_touch_pickup_marker(int x, int y) {
  host_in_drag = 1;
  bool found = t08c_touch_pickup_marker(x, y);
  host_in_drag = 0;
  return found;
}
#define T08C_TPM_int t08c_touch_pickup_marker(int
#define T08C_TPM_touch_x host_touch_pickup_marker(touch_x
#define touch_pickup_marker(a, b) T08C_TPM_##a, b)

#include "ui.c"
#undef main
#undef save_snp
#undef save_bmp
#undef save_tiff
#undef save_cal
#undef save_bin
#undef load_snp
#undef load_bmp
#undef load_tiff
#undef load_cal
#undef load_cmd

static void msObjectInit(MemoryStream *msp, uint8_t *buffer, size_t size, size_t eos) {
  (void)msp; (void)buffer; (void)size; (void)eos;
}
// The external definition of a C99 inline function in nanovna.h.
extern inline freq_t get_sweep_frequency(uint16_t type);

// -------- The menu tables and callbacks of ui.c, by name --------
#define MENUS(M) \
  M(menu_back) M(menu_sdcard_browse) M(menu_sdcard) M(menu_calop) \
  M(menu_save) M(menu_recall) M(menu_power) M(menu_cal) \
  M(menu_trace) M(menu_format4) M(menu_formatS21) M(menu_format3) \
  M(menu_format2) M(menu_formatS11) M(menu_scale) M(menu_transform) \
  M(menu_bandwidth) M(menu_smooth_count) M(menu_display) M(menu_sweep_points) \
  M(menu_stimulus) M(menu_marker_sel) M(menu_marker_ops) M(menu_marker_s21smith) \
  M(menu_marker_s11smith) M(menu_measure_lc) M(menu_measure_cable) M(menu_measure_resonance) \
  M(menu_measure_s21) M(menu_measure_filter) M(menu_measure) M(menu_marker) \
  M(menu_dfu) M(menu_serial_speed) M(menu_connection) M(menu_clear) \
  M(menu_offset) M(menu_device1) M(menu_rtc) M(menu_device) \
  M(menu_config) M(menu_top)

#define COMMON_CALLBACKS(M) \
  M(menu_back_cb) M(menu_sdcard_browse_cb) M(menu_sdcard_cb) \
  M(menu_vna_mode_acb) M(menu_calop_acb) M(menu_caldone_cb) \
  M(menu_save_acb) M(menu_recall_acb) M(menu_power_acb) \
  M(menu_power_sel_acb) M(menu_cal_range_acb) M(menu_cal_reset_cb) \
  M(menu_cal_apply_acb) M(menu_cal_enh_acb) M(menu_trace_acb) \
  M(menu_stored_trace_acb) M(menu_format_acb) M(menu_auto_scale_cb) \
  M(menu_scale_keyboard_acb) M(menu_keyboard_acb) M(menu_transform_acb) \
  M(menu_transform_filter_acb) M(menu_transform_window_acb) M(menu_bandwidth_acb) \
  M(menu_smooth_acb) M(menu_traces_acb) M(menu_channel_acb) \
  M(menu_bandwidth_sel_acb) M(menu_points_acb) M(menu_points_sel_acb) \
  M(menu_marker_sel_acb) M(menu_marker_disable_all_cb) M(menu_marker_delta_acb) \
  M(menu_marker_op_cb) M(menu_marker_smith_acb) M(menu_measure_acb) \
  M(menu_marker_search_dir_cb) M(menu_marker_tracking_acb) M(menu_dfu_cb) \
  M(menu_serial_speed_acb) M(menu_serial_speed_sel_acb) M(menu_config_cb) \
  M(menu_offset_acb) M(menu_band_sel_acb) M(menu_rtc_out_acb) \
  M(menu_offset_sel_acb) M(menu_measure_cb) M(menu_pause_acb)

#ifdef __LCD_BRIGHTNESS__
#define CALLBACKS(M) COMMON_CALLBACKS(M) M(menu_brightness_acb)
#else
#define CALLBACKS(M) COMMON_CALLBACKS(M)
#endif

typedef struct { const char *name; const void *address; int count; } named_t;
#define MENU_ENTRY(name) {#name, name, (int)(sizeof(name) / sizeof(name[0]))},
#define CALLBACK_ENTRY(name) {#name, (const void *)name, 0},
static const named_t menu_names[] = { MENUS(MENU_ENTRY) };
static const named_t callback_names[] = { CALLBACKS(CALLBACK_ENTRY) };
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

static const char *name_of(const void *address) {
  if (address == NULL) return "-";
  for (size_t i = 0; i < COUNT(menu_names); i++)
    if (menu_names[i].address == address) return menu_names[i].name;
  for (size_t i = 0; i < COUNT(callback_names); i++)
    if (callback_names[i].address == address) return callback_names[i].name;
  return "?";
}

static void print_hex(const char *text) {
  if (text == NULL || text[0] == 0) { printf("="); return; }
  for (const unsigned char *c = (const unsigned char *)text; *c; c++) printf("%02x", *c);
}

static unsigned bits(float value) {
  union { float f; uint32_t u; } u = { value };
  return u.u;
}

static void print_item(const char *tag, const char *menu, int position, const menuitem_t *item) {
  printf("%s\t%s\t%d\t%d\t%d\t", tag, menu, position, item->type, item->data);
  if (item->label == NULL) printf("-");
  else if (item->label[0] == 0) printf("=");
  else for (const unsigned char *c = (const unsigned char *)item->label; *c; c++) printf("%02x", *c);
  printf("\t%s\n", name_of(item->reference));
}

static int run_events(void);

int main(int argc, char **argv) {
  if (argc > 1) return run_events();
  for (size_t i = 0; i < COUNT(menu_names); i++) {
    const menuitem_t *table = menu_names[i].address;
    // The table as written.
    for (int k = 0; k < menu_names[i].count; k++) print_item("item", menu_names[i].name, k, &table[k]);
    // The buttons that the engine shows for it: `menu_next_item`, ui.c:2904.
    int position = 0;
    for (const menuitem_t *item = table; item; item = menu_next_item(item))
      print_item("walk", menu_names[i].name, position++, item);
  }
  printf("board\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\n", LCD_WIDTH, LCD_HEIGHT, AREA_WIDTH_NORMAL,
         AREA_HEIGHT_NORMAL, MENU_BUTTON_WIDTH, MENU_BUTTON_MIN, MENU_BUTTON_MAX, MENU_BUTTON_Y_OFFSET,
         MENU_STACK_DEPTH_MAX);
  // The keypad tables: modes, layouts and the two button grids.
  static const struct { keyboard_cb_t address; const char *name; } input_names[] = {
    {input_freq, "freq"}, {input_var_delay, "var_delay"}, {input_points, "points"},
    {input_amplitude, "amplitude"}, {input_scale, "scale"}, {input_ref, "ref"},
    {input_edelay, "edelay"}, {input_s21_offset, "s21_offset"}, {input_velocity, "velocity"},
    {input_cable_len, "cable_len"}, {input_xtal, "xtal"}, {input_harmonic, "harmonic"},
    {input_vbat, "vbat"}, {input_measure_r, "measure_r"}, {input_date_time, "date_time"},
    {input_rtc_cal, "rtc_cal"}, {input_filename, "filename"},
  };
  for (int i = 0; i < KM_NONE; i++) {
    const keypads_list *mode = &keypads_mode_tbl[i];
    int callback = -1;
    for (size_t k = 0; k < COUNT(input_names); k++)
      if (input_names[k].address == mode->cb) callback = (int)k;
    printf("km\t%d\t%d\t%d\t%d\t", i, mode->keypad_type, mode->data, callback);
    print_hex(mode->name);
    printf("\n");
  }
  for (size_t i = 0; i < COUNT(keypad_type_list); i++) {
    const keypads_t *pad = keypad_type_list[i];
    printf("kp\t%d\t%d\t%d\t", (int)i, pad->size, pad->type);
    for (int k = 0; k < pad->size; k++) printf("%02x%02x", pad->buttons[k].pos, pad->buttons[k].c);
    printf("\n");
  }
  for (size_t i = 0; i < COUNT(key_pos); i++)
    printf("keypos\t%d\t%d\t%d\t%d\t%d\n", (int)i, key_pos[i].x_offs, key_pos[i].y_offs,
           key_pos[i].width, key_pos[i].height);
  printf("font\t%d\t%d\t%d\n", FONT_WIDTH, FONT_GET_HEIGHT, _USE_FONT_ != _USE_SMALL_FONT_);
  // The mode bits that `apply_VNA_mode` has a table row for.
  printf("modes\t%d\n", (int)COUNT(vna_mode_data));
  printf("plotarea\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t", OFFSETX, OFFSETY, HEIGHT, FREQUENCIES_XPOS2,
         FREQUENCIES_XPOS3, MARKER_PICKUP_DISTANCE, UI_MARKER_Y0, CALIBRATION_OFFSET, FONT_STR_HEIGHT);
  print_hex(BOARD_NAME);
  printf("\ntouchmark\t%d\t%d\t%d\t%d\t", TOUCH_MARK_W, TOUCH_MARK_H, TOUCH_MARK_X, TOUCH_MARK_Y);
  for (size_t i = 0; i < sizeof(touch_bitmap); i++) printf("%02x", touch_bitmap[i]);
  putchar('\n');
  printf("browser\t%d\n", FILES_PER_PAGE);
  for (int i = 0; i < FILE_BUTTON_FILE + FILES_PER_PAGE; i++) {
    browser_btn_t b;
    browser_get_button_pos(i, &b);
    printf("browserbtn\t%d\t%d\t%d\t%d\t%d\t%d\n", i, b.x, b.y, b.w, b.h, b.ofs);
  }
  for (int i = 0; info_about[i]; i++) {
    printf("info\t%d\t", i);
    print_hex(info_about[i]);
    putchar('\n');
  }
  printf("icons\t%d\t%d\t%d\t", ICON_WIDTH, ICON_HEIGHT, ICON_SIZE);
  for (size_t i = 0; i < sizeof(button_icons); i++) printf("%02x", button_icons[i]);
  putchar('\n');
  // The plot texts and trace properties that the event test gives to its Rust host.
  for (int t = 0; t < HOST_TRACE_TYPES; t++) {
    #undef trace_info_list
    const trace_info_t *info = &trace_info_list[t];
    printf("trace\t%d\t%d\t%08x\t%08x\t", t, info->get_value_cb != NULL, bits(info->refpos),
           bits(info->scale_unit));
    print_hex(info->symbol);
    printf("\t");
    print_hex(get_trace_typename(t, -1));
    printf("\n");
  }
  for (int f = 0; f < MS_END; f++) {
    printf("smith\t%d\t", f);
    print_hex(get_smith_format_names(f));
    printf("\t");
    print_hex(get_trace_typename(TRC_SMITH, f));
    printf("\n");
  }
  return 0;
}

// ======== The event mode ========
systime_t host_systime;
GPIO_TypeDef host_gpioc;
RTC_TypeDef host_rtc;
void host_wfi_hook(void) {}

static void host_log(const char *format, ...) {
  va_list ap;
  va_start(ap, format);
  vprintf(format, ap);
  va_end(ap);
  putchar('\n');
}

static void host_hex(const char *text) {
  if (text[0] == 0) putchar('-');
  for (const unsigned char *c = (const unsigned char *)text; *c; c++) printf("%02x", *c);
}

// -------- Scripted time and inputs --------
// An input change takes effect when the scripted time reaches it. Time moves
// only in the sleeps of ui.c, so a loop that polls an input must sleep.
typedef struct { uint32_t at; int kind, a, b, c; } host_event_t;
enum { HOST_BUTTONS, HOST_TOUCH, HOST_UNTOUCH, HOST_REMOTE, HOST_DONE };
static host_event_t host_events[64];
static int host_event_count;
static int host_touch_down, host_touch_x, host_touch_y, host_yp_pulldown;

void remote_touch_set(uint16_t state, int16_t x, int16_t y);

static void host_apply(void) {
  for (int i = 0; i < host_event_count; i++) {
    host_event_t *e = &host_events[i];
    if (e->kind == HOST_DONE || (int32_t)(host_systime - e->at) < 0) continue;
    if (e->kind == HOST_BUTTONS) host_buttons = (uint32_t)e->a << GPIOA_LEVER1;
    if (e->kind == HOST_TOUCH) { host_touch_down = 1; host_touch_x = e->a; host_touch_y = e->b; }
    if (e->kind == HOST_UNTOUCH) host_touch_down = 0;
    if (e->kind == HOST_REMOTE) remote_touch_set((uint16_t)e->a, (int16_t)e->b, (int16_t)e->c);
    e->kind = HOST_DONE;
  }
}

// A wait loop whose input never comes would fill the record without end: a
// script that waits this often has failed, and the program stops. The test
// has the same limit for the Rust side and a size limit for this record.
static uint32_t host_sleeps;

static void host_sleep(uint32_t ms) {
  host_log("sleep %u", (unsigned)ms);
  if (++host_sleeps > 200000) {
    fflush(stdout);
    fprintf(stderr, "runaway wait loop\n");
    exit(3);
  }
  host_systime += MS2ST(ms);
  host_apply();
}

void chThdSleepMilliseconds(uint32_t ms) { host_sleep(ms); }
void osalSysLock(void) {}
void osalSysUnlock(void) {}
void osalThreadDequeueNextI(threads_queue_t *tqp, msg_t msg) { (void)tqp; (void)msg; }
msg_t osalThreadEnqueueTimeoutS(threads_queue_t *tqp, systime_t time) { (void)tqp; (void)time; return MSG_OK; }
void osalOsRescheduleS(void) {}

// The four lines of the touch panel. The ADC model needs the mode of Y+: the
// panel is sensed with Y+ pulled down, and measured with Y+ as an ADC input.
void host_pin(int port_a, int pad, int op) {
  const char *line = port_a ? (pad == GPIOA_XP ? "XP" : "YP") : (pad == GPIOB_XN ? "XN" : "YN");
  if (!(op & HOST_PIN_MODE)) { host_log("pin %s %d", line, op); return; }
  int mode = op & ~HOST_PIN_MODE;
  if (port_a && pad == GPIOA_YP) host_yp_pulldown = mode == PAL_MODE_INPUT_PULLDOWN;
  host_log("pin %s mode %s", line,
           mode == PAL_MODE_INPUT ? "in" : mode == PAL_MODE_INPUT_PULLDOWN ? "pd" :
           mode == PAL_MODE_INPUT_ANALOG ? "an" : "out");
}

uint16_t adc_single_read(uint32_t chsel) {
  int y = chsel == ADC_TOUCH_Y;
  int value = !y ? host_touch_x : host_yp_pulldown ? (host_touch_down ? 3000 : 0) : host_touch_y;
  host_log("adc %c %d", y ? 'Y' : 'X', value);
  return (uint16_t)value;
}
void adc_start_analog_watchdog(void) { host_log("wdg 1"); }
void adc_stop_analog_watchdog(void) { host_log("wdg 0"); }

// -------- Text patterns --------
// The formatter is another module (T07). Here a conversion prints as its
// specification and the raw argument, "{.6F:4974240a}", so the record shows
// the pattern and the arguments that ui.c gives. "%s" and "%%" print as the
// formatter prints them, which keeps the line count and the length rule.
static int host_vrender(char *out, int size, const char *fmt, va_list ap) {
  int n = 0;
#define PUT(c) do { char _c = (c); if (n < size - 1) out[n++] = _c; } while (0)
  for (; *fmt; fmt++) {
    if (*fmt != '%') { PUT(*fmt); continue; }
    const char *spec = ++fmt;
    while (*fmt && strchr("-+ .0123456789bjl", *fmt)) fmt++;
    char conversion = *fmt;
    if (conversion == 0) break;
    if (conversion == '%') { PUT('%'); continue; }
    if (conversion == 's') {
      const char *s = va_arg(ap, const char *);
      if (s == NULL) s = "(null)";
      for (; *s; s++) PUT(*s);
      continue;
    }
    char value[32];
    if (conversion == 'd' || conversion == 'i') {
      snprintf(value, sizeof value, "%d", (int)va_arg(ap, int32_t));
    } else if (conversion == 'F' || conversion == 'f') {
      float f;
      if (memchr(spec, 'b', (size_t)(fmt - spec))) {
        uint32_t u = va_arg(ap, uint32_t);
        memcpy(&f, &u, sizeof f);
      } else {
        f = (float)va_arg(ap, double);
      }
      snprintf(value, sizeof value, "%08x", bits(f));
    } else {
      snprintf(value, sizeof value, "%u", (unsigned)va_arg(ap, uint32_t));
    }
    PUT('{');
    for (const char *c = spec; c <= fmt; c++) PUT(*c);
    PUT(':');
    for (const char *c = value; *c; c++) PUT(*c);
    PUT('}');
  }
#undef PUT
  if (size > 0) out[n] = 0;
  return n;
}

static int host_plot_printf(char *buffer, int size, const char *format, ...) {
  va_list ap;
  va_start(ap, format);
  int n = host_vrender(buffer, size, format, ap);
  va_end(ap);
  return n;
}

// -------- The display --------
void lcd_set_colors(uint16_t fg, uint16_t bg) { host_log("colors %d %d", fg, bg); }
void lcd_set_background(uint16_t bg) { host_log("bg %d", bg); }
void lcd_set_foreground(uint16_t fg) { host_log("fg %d", fg); }
void lcd_fill(int x, int y, int w, int h) { host_log("fill %d %d %d %d", x, y, w, h); }
void lcd_blitBitmap(uint16_t x, uint16_t y, uint16_t width, uint16_t height, const uint8_t *bitmap) {
  int bytes = ((width + 7) / 8) * height;
  if (bytes > 64) { fprintf(stderr, "bitmap of %d bytes\n", bytes); exit(3); }
  printf("bitmap %d %d %d %d ", x, y, width, height);
  for (int i = 0; i < bytes; i++) printf("%02x", bitmap[i]);
  putchar('\n');
}
void lcd_drawfont(uint8_t ch, int x, int y) { host_log("digit %d %d %d", ch, x, y); }
int lcd_drawchar_size(uint8_t ch, int x, int y, uint8_t size) {
  host_log("char %d %d %d %d", ch, x, y, size);
  return 0;
}
void lcd_drawstring_size(const char *str, int x, int y, uint8_t size) {
  printf("textsize ");
  host_hex(str);
  printf(" %d %d %d\n", x, y, size);
}
void lcd_set_flip(bool flip) { host_log("flip %d", flip); }
void lcd_clear_screen(void) { host_log("clear"); }
void lcd_line(int x0, int y0, int x1, int y1) { host_log("line %d %d %d %d", x0, y0, x1, y1); }
void dac_setvalue_ch2(uint16_t code) { host_log("backlight %d", code); }
#ifndef lcd_set_font
void lcd_set_font(int type) { host_log("font %d", type == FONT_SMALL); }
#endif
int lcd_printf(int x, int y, const char *fmt, ...) {
  char text[256];
  va_list ap;
  va_start(ap, fmt);
  int n = host_vrender(text, sizeof text, fmt, ap);
  va_end(ap);
  printf("text %d %d ", x, y);
  host_hex(text);
  putchar('\n');
  return n;
}

// -------- The stand-ins --------
static int host_save_result;
static uint32_t host_slot_mask;
static properties_t host_slot;

static void host_claim(int flag) { host_log("claim %d", flag); sweep_mode |= flag; }

// -------- The SD card --------
// The scripted card: whether it mounts, how many files of each format it
// has, and what the file half reports. File `i` of a format is `F000i.ext`.
static int host_card, host_card_files, host_card_load, host_card_close, host_card_open, host_card_save;
static unsigned host_dir_next, host_dir_reads;
enum { HOST_DIR_READS = 1000000 };

static void host_release_sd(void) {
  host_log("release_sd %d", measurement_io_active);
  sweep_mode &= ~SWEEP_UI_BUSY;
}
uint32_t rtc_get_FAT(void) { return 0x5d88a2c0; }
FRESULT f_mount(FATFS *fs, const TCHAR *path, BYTE opt) {
  (void)fs; (void)path; (void)opt;
  return host_card ? FR_OK : FR_NOT_READY;
}
FRESULT f_opendir(DIR *dp, const TCHAR *path) {
  (void)path;
  host_log("opendir %s", dp->pat);
  host_dir_next = 0;
  return FR_OK;
}
// The state line has the count of these reads: where the walk of the port
// ends is not in the display record.
FRESULT f_readdir(DIR *dp, FILINFO *fno) {
  if (++host_dir_reads > HOST_DIR_READS) { fprintf(stderr, "runaway directory walk\n"); exit(3); }
  fno->fattrib = 0;
  fno->fname[0] = 0;
  if (host_dir_next < (unsigned)host_card_files)
    snprintf(fno->fname, sizeof fno->fname, "F%04u.%s", host_dir_next++, dp->pat);
  return FR_OK;
}
FRESULT f_closedir(DIR *dp) { (void)dp; return FR_OK; }
FRESULT f_unlink(const TCHAR *path) {
  printf("unlink "); host_hex(path); putchar('\n');
  if (host_card_files > 0) host_card_files--;
  return FR_OK;
}
FRESULT f_open(FIL *fp, const TCHAR *path, BYTE mode) {
  (void)fp;
  printf("open "); host_hex(path); printf(" %c\n", mode & FA_CREATE_ALWAYS ? 'w' : 'r');
  return host_card_open ? FR_NO_FILE : FR_OK;
}
FRESULT f_close(FIL *fp) { (void)fp; return host_card_close ? FR_DISK_ERR : FR_OK; }
#define X(name) \
  static FRESULT name(FIL *f, uint8_t format) { \
    (void)f; \
    host_log("save %d", format); \
    return host_card_save ? FR_DISK_ERR : FR_OK; \
  }
T08C_SAVERS(X)
#undef X
// What a loader gives: nothing for a clean load, or one of the texts of
// ui.c:1597-2060.
#define X(name) \
  static const char *name(FIL *f, FILINFO *fno, uint8_t format) { \
    (void)f; \
    printf("load %d ", format); host_hex(fno->fname); putchar('\n'); \
    switch (host_card_load) { \
      case 1: return partial_import; \
      case 2: return cal_crc_warning; \
      case 3: return "Format err"; \
      case 4: return "Read err"; \
      default: return NULL; \
    } \
  }
T08C_LOADERS(X)
#undef X
static void host_area(int width, int height) { host_log("area %d %d", width, height); }
static void host_cal_collect(int standard) {
  host_log("cal_collect %d", standard);
  cal_status |= 1 << standard;
}
static void host_cal_done(void) { host_log("cal_done"); cal_status |= CALSTAT_APPLY; }
static int host_save_slot(int slot) {
  host_log("save_slot %d", slot);
  if (host_save_result == 0) lastsaveid = slot;
  return host_save_result;
}
static int host_save_config(void) { host_log("save_config"); return host_save_result; }
static const properties_t *host_get_properties(int slot) {
  host_log("slot_range %d", slot);
  if (!((host_slot_mask >> slot) & 1)) return NULL;
  host_slot._frequency0 = 1000000u * (uint32_t)(slot + 1);
  host_slot._frequency1 = 2000000u * (uint32_t)(slot + 1) + 1;
  return &host_slot;
}
static void host_serial_speed(uint32_t speed) {
  host_log("serial_speed %u", (unsigned)speed);
  config._serial_speed = speed;
}
static void host_marker_search_dir(int from, int direction) {
  // Without an active marker C reads the index outside the marker array; the
  // search then returns at once, so the value is not part of the record.
  if (active_marker == MARKER_INVALID) host_log("marker_search_dir - %d", direction);
  else host_log("marker_search_dir %d %d", from, direction);
}
static void host_measure_mode(int mode) {
  host_log("measure_mode %d", mode);
  current_props._measure = mode;
}
static float host_group_delay(int index, const float *v) {
  host_log("group_delay %d", index);
  return v[1] * 1e-9f;
}
static void host_toggle_stored(int index) {
  host_log("toggle_stored %d", index);
  host_stored ^= 1 << index;
}
static float host_atof(const char *text) {
  printf("atof ");
  host_hex(text);
  putchar('\n');
  return strtof(text, NULL);
}
static uint32_t host_atoui(const char *text) {
  printf("atoui ");
  host_hex(text);
  putchar('\n');
  return (uint32_t)strtoull(text, NULL, 10);
}
static void host_rtc_set_cal(float ppm) {
  host_log("rtc_trim %08x", bits(ppm));
  host_rtc_cal = ppm;
}
// The plot model of both test hosts: point `index` of trace `t` is at
// x = 2 * index + 5 * t and y = 60 + 40 * t in the plot area.
static int host_distance_model(int t, int index, int x, int y) {
  int dx = x - (2 * index + 5 * t), dy = y - (60 + 40 * t);
  return dx * dx + dy * dy;
}
// The parameter types of `distance_to_index` (nanovna.h:1123), so that a
// call narrows its arguments as it does in the firmware.
static int host_distance(int8_t t, uint16_t index, int16_t x, int16_t y) {
  int distance = host_distance_model(t, index, x, y);
  host_log("distance %d %d %d %d %d", t, index, x, y, distance);
  return distance;
}
// `search_nearest_index` takes `int` and gives each point to
// `distance_to_index` (plot.c:1058-1063), which narrows it.
static int host_nearest(int x, int y, int t) {
  int nearest = -1, least = MARKER_PICKUP_DISTANCE * MARKER_PICKUP_DISTANCE;
  for (int i = 0; i < sweep_points; i++) {
    int distance = host_distance_model(t, i, (int16_t)x, (int16_t)y);
    if (distance >= least) continue;
    least = distance;
    nearest = i;
  }
  host_log("nearest %d %d %d %d", x, y, t, nearest);
  return nearest;
}
static void host_redraw_marker(int marker) {
  host_log("redraw_marker %d", marker);
  if (host_in_drag) host_sleep(1);
}
// `rtc_get_tr_bin` and `rtc_get_dr_bin` as rtc_v2.c:22-33 has them.
uint32_t rtc_get_tr_bin(void) {
  uint32_t tr = host_rtc.TR;
  return (tr & 0x0F0F0F) + ((tr & 0x707070) >> 1) + ((tr & 0x707070) >> 3);
}
uint32_t rtc_get_dr_bin(void) {
  uint32_t dr = host_rtc.DR;
  return (dr & 0x000F0F0F) + ((dr & 0x00F01030) >> 1) + ((dr & 0x00F01030) >> 3);
}
static int16_t host_vbat = 4123;
int16_t adc_vbat_read(void) { host_log("battery"); return host_vbat; }
void boardDFUEnter(void) { host_log("dfu"); }
static float host_value(int index, const float *v) {
  host_log("value %d", index);
  return v[0];
}
void si5351_set_power(uint8_t drive) { host_log("synth_power %d", drive); }
void si5351_set_frequency_offset(int32_t offset) {
  host_log("freq_offset %d", (int)offset);
  config._IF_freq = offset;
}
void si5351_set_band_mode(uint16_t mode) { host_log("band_mode %d", mode); }
void si5351_set_tcxo(uint32_t xtal) {
  host_log("tcxo %u", (unsigned)xtal);
  config._xtal_freq = xtal;
}

// -------- The state after each event --------
static void host_state(void) {
  printf("state mode=%d level=%d menu=%s sel=%d bh=%d km=%d kt=%d lb=%d tx=%d ty=%d tr=%d td=%d wd=%d kp=",
         ui_mode, menu_current_level, name_of(menu_stack[menu_current_level]), selection,
         menu_button_height, keypad_mode, keyboard_temp, (int)(last_button >> GPIOA_LEVER1),
         last_touch_x, last_touch_y, touch_remote, last_touch_status, touch_status_flag);
  for (size_t i = 0; i < sizeof kp_buf; i++) printf("%02x", (unsigned char)kp_buf[i]);
  printf(" | sm=%02x rq=%04x vm=%04x lm=%d bw=%d bm=%d if=%d ser=%u xtal=%u thr=%u vbat=%u mr=%08x br=%d",
         sweep_mode, redraw_request, config._vna_mode, lever_mode, config._bandwidth, config._band_mode,
         (int)config._IF_freq, (unsigned)config._serial_speed, (unsigned)config._xtal_freq,
         (unsigned)config._harmonic_freq_threshold, config._vbat_offset, bits(config._measure_r),
         config._brightness);
  printf(" tc=%d,%d,%d,%d", config._touch_cal[0], config._touch_cal[1], config._touch_cal[2],
         config._touch_cal[3]);
  printf(" | f0=%u f1=%u pts=%d cs=%04x pm=%04x ct=%d am=%d pv=%d pw=%d cpw=%d ms=%d vf=%d ed=%08x,%08x "
         "vd=%08x s21=%08x vq=%u sf=%d ls=%d cable=%08x st=%d rtc=%d",
         (unsigned)frequency0, (unsigned)frequency1, sweep_points, cal_status, props_mode, current_trace,
         active_marker, previous_marker, current_props._power, cal_power, current_props._measure,
         velocity_factor, bits(current_props._electrical_delay[0]), bits(current_props._electrical_delay[1]),
         bits(current_props._var_delay), bits(s21_offset), (unsigned)var_freq, get_smooth_factor(),
         lastsaveid, bits(real_cable_len), host_stored, host_rtc_output);
  printf(" | fc=%d pg=%d ff=%d io=%d dr=%u", file_count, current_page,
         browser_mode | save_retry_notice << 2, measurement_io_active, host_dir_reads);
  for (int t = 0; t < TRACES_MAX; t++)
    printf(" | T%d %d,%d,%d,%d,%08x,%08x", t, trace[t].enabled, trace[t].type, trace[t].channel,
           trace[t].smith_format, bits(trace[t].scale), bits(trace[t].refpos));
  for (int m = 0; m < MARKERS_MAX; m++)
    printf(" | M%d %d,%d,%u", m, markers[m].enabled, markers[m].index, (unsigned)markers[m].frequency);
  putchar('\n');
}

// -------- The script --------
static const menuitem_t *menu_by_name(const char *name) {
  for (size_t i = 0; i < COUNT(menu_names); i++)
    if (strcmp(menu_names[i].name, name) == 0) return menu_names[i].address;
  fprintf(stderr, "no menu %s\n", name);
  exit(2);
}

static float from_bits(long long value) {
  uint32_t u = (uint32_t)value;
  float f;
  memcpy(&f, &u, sizeof f);
  return f;
}

static void host_poke(const char *name, long long v) {
#define SET(n, lvalue) if (strcmp(name, n) == 0) { lvalue = v; return; }
#define SETF(n, lvalue) if (strcmp(name, n) == 0) { lvalue = from_bits(v); return; }
  SET("current_trace", current_trace) SET("active_marker", active_marker)
  SET("previous_marker", previous_marker) SET("cal_status", cal_status) SET("props_mode", props_mode)
  SET("sweep_mode", sweep_mode) SET("vna_mode", config._vna_mode) SET("lever_mode", lever_mode)
  SET("power", current_props._power) SET("cal_power", cal_power) SET("measure", current_props._measure)
  SET("lastsave", lastsaveid) SET("slot_mask", host_slot_mask) SET("save_result", host_save_result)
  SET("band_mode", config._band_mode) SET("bandwidth", config._bandwidth)
  SET("serial_speed", config._serial_speed) SET("if_freq", config._IF_freq)
  SET("brightness", config._brightness) SET("var_freq", var_freq) SET("velocity", velocity_factor)
  SET("rtc_out", host_rtc_output) SET("stored", host_stored) SET("rtc_tr", host_rtc.TR)
  SET("rtc_dr", host_rtc.DR) SET("cal_points", cal_sweep_points) SET("cal_f0", cal_frequency0)
  SET("cal_f1", cal_frequency1) SET("redraw", redraw_request) SET("selection", selection)
  SET("bdcr", host_rcc.BDCR) SET("vbat_mv", host_vbat) SET("xtal", config._xtal_freq)
  SET("f0", frequency0) SET("f1", frequency1)
  SETF("edelay0", current_props._electrical_delay[0]) SETF("edelay1", current_props._electrical_delay[1])
  SETF("var_delay", current_props._var_delay) SETF("cable", real_cable_len) SETF("rtc_cal", host_rtc_cal)
  SETF("s21", s21_offset) SETF("measure_r", config._measure_r)
  SET("card", host_card) SET("card_files", host_card_files) SET("card_load", host_card_load)
  SET("card_close", host_card_close) SET("card_open", host_card_open) SET("card_save", host_card_save)
  SET("card_restore", host_card_restore) SET("capture", host_capture)
  SET("direct", direct_command_active)
#undef SET
#undef SETF
  fprintf(stderr, "no field %s\n", name);
  exit(2);
}

static int run_events(void) {
  char line[256], word[64], name[64];
  for (int t = 0; t < HOST_TRACE_TYPES; t++) {
    host_trace_info[t] = trace_info_list[t];
    if (host_trace_info[t].get_value_cb) host_trace_info[t].get_value_cb = host_value;
  }
  host_rtc.TR = 0x00123456;
  host_rtc.DR = 0x0024a915;
  load_default_properties();
  update_frequencies();
  // `touch_init` (ui.c:454) without its timer: the panel in the sense state.
  touch_prepare_sense();
  touch_start_watchdog();
  while (fgets(line, sizeof line, stdin)) {
    long long a = 0, b = 0, c = 0;
    uint32_t delay = 0;
    char *text = line;
    line[strcspn(line, "\n")] = 0;
    if (line[0] == 0 || line[0] == '#') continue;
    // Numbers are decimal or, with "0x", hexadecimal; none has a leading zero.
    printf("> %s\n", line);
    if (sscanf(text, "at %lli", &a) == 1) {
      delay = (uint32_t)a;
      text = strchr(text + 3, ' ') + 1;
    }
    a = 0;
    if (sscanf(text, "%63s", word) != 1) continue;
    if (strcmp(word, "buttons") == 0 || strcmp(word, "touch") == 0 || strcmp(word, "untouch") == 0 ||
        strcmp(word, "remote") == 0) {
      sscanf(text, "%*s %lli %lli %lli", &a, &b, &c);
      // The inputs of one script are few; the list keeps the served ones.
      if (host_event_count == (int)COUNT(host_events)) {
        int kept = 0;
        for (int i = 0; i < host_event_count; i++)
          if (host_events[i].kind != HOST_DONE) host_events[kept++] = host_events[i];
        host_event_count = kept;
      }
      host_event_t *e = &host_events[host_event_count++];
      e->at = host_systime + MS2ST(delay);
      e->kind = word[0] == 'b' ? HOST_BUTTONS : word[0] == 't' ? HOST_TOUCH :
                word[0] == 'u' ? HOST_UNTOUCH : HOST_REMOTE;
      e->a = (int)a;
      e->b = (int)b;
      e->c = (int)c;
      host_apply();
    } else if (strcmp(word, "poke") == 0) {
      sscanf(text, "%*s %63s %lli", name, &a);
      host_poke(name, a);
    } else if (strcmp(word, "trace") == 0 || strcmp(word, "marker") == 0) {
      sscanf(text, "%*s %lli %63s %lli", &a, name, &b);
      if (word[0] == 't') {
        trace_t *t = &trace[a];
        if (strcmp(name, "enabled") == 0) t->enabled = b;
        else if (strcmp(name, "type") == 0) t->type = b;
        else if (strcmp(name, "channel") == 0) t->channel = b;
        else if (strcmp(name, "smith") == 0) t->smith_format = b;
        else if (strcmp(name, "scale") == 0) t->scale = from_bits(b);
        else t->refpos = from_bits(b);
      } else {
        marker_t *m = &markers[a];
        if (strcmp(name, "enabled") == 0) m->enabled = b;
        else if (strcmp(name, "index") == 0) m->index = b;
        else m->frequency = b;
      }
    } else if (strcmp(word, "fill") == 0) {
      for (int ch = 0; ch < 2; ch++)
        for (int i = 0; i < SWEEP_POINTS_MAX; i++) {
          measured[ch][i][0] = (float)(i - 20) * 0.125f * (float)(ch + 1);
          measured[ch][i][1] = (float)i * 0.5f;
        }
    } else if (strcmp(word, "set") == 0 || strcmp(word, "push") == 0) {
      sscanf(text, "%*s %63s", name);
      if (word[0] == 's') menu_set_submenu(menu_by_name(name));
      else menu_push_submenu(menu_by_name(name));
    } else if (strcmp(word, "mode_menu") == 0) {
      ui_mode_menu();
    } else if (strcmp(word, "mode_normal") == 0) {
      ui_mode_normal();
    } else if (strcmp(word, "keypad") == 0) {
      sscanf(text, "%*s %lli", &a);
      ui_mode_keypad((int)a);
    } else if (strcmp(word, "process") == 0) {
      sscanf(text, "%*s %lli", &a);
      operation_requested = (uint8_t)a;
      ui_process();
      host_state();
    } else if (strcmp(word, "draw") == 0) {
      sscanf(text, "%*s %lli", &a);
      menu_draw((uint32_t)a);
    } else if (strcmp(word, "msg") == 0) {
      sscanf(text, "%*s %lli", &a);
      ui_message_box("Head", a & 0x10000 ? NULL : "Text", (uint32_t)(a & 0xffff));
    } else if (strcmp(word, "touchcal") == 0) {
      ui_touch_cal_exec();
      host_state();
    } else if (strcmp(word, "touchtest") == 0) {
      ui_touch_draw_test();
      host_state();
    } else if (strcmp(word, "brightness") == 0) {
#ifdef __LCD_BRIGHTNESS__
      sscanf(text, "%*s %lli", &a);
      lcd_setBrightness((uint16_t)a);
#endif
    } else if (strcmp(word, "apply_mode") == 0) {
      sscanf(text, "%*s %lli %lli", &a, &b);
      apply_VNA_mode((uint16_t)a, (vna_mode_ops)b);
    } else if (strcmp(word, "advance") == 0) {
      sscanf(text, "%*s %lli", &a);
      host_systime += MS2ST(a);
      host_apply();
    } else if (strcmp(word, "state") == 0) {
      host_state();
    } else {
      fprintf(stderr, "no command %s\n", word);
      return 2;
    }
    fflush(stdout);
  }
  return 0;
}
