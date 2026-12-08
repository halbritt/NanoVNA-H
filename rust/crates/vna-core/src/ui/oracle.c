// Host oracle for vna_core::ui, built by tests/t08c_menu.rs from the pinned C
// sources (the baseline cb6427c, never the working tree).
//
// ui.c compiles for the host with the firmware files it calls and with the
// host stubs of tests/host. Milestone M0 reads the menu tables back from the
// compiled C: every item of every table, and the walk of `menu_next_item` over
// each table. The program calls no firmware function, so the hardware that
// ui.c names stays unresolved at link time (see the test for the flag).
#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "tests/host/stubs/hal.h"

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

#define main firmware_main
#include "common.c"
#include "data_storage.c"
#include "main.c"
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
#undef palReadPort
#undef palSetPadMode
#undef palSetPad
#undef palClearPad
#define palReadPort(port) (host_buttons)
#define palSetPadMode(port, pad, mode) host_pin((port) == GPIOA, (pad), 0x100 | (mode))
#define palSetPad(port, pad) host_pin((port) == GPIOA, (pad), 1)
#define palClearPad(port, pad) host_pin((port) == GPIOA, (pad), 0)

#include "ui.c"
#undef main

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

static void print_item(const char *tag, const char *menu, int position, const menuitem_t *item) {
  printf("%s\t%s\t%d\t%d\t%d\t", tag, menu, position, item->type, item->data);
  if (item->label == NULL) printf("-");
  else if (item->label[0] == 0) printf("=");
  else for (const unsigned char *c = (const unsigned char *)item->label; *c; c++) printf("%02x", *c);
  printf("\t%s\n", name_of(item->reference));
}

int main(void) {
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
  return 0;
}
