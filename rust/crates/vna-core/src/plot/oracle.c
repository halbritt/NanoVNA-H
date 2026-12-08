// Host oracle for vna_core::plot, loaded by tests/t08b_frames.rs.
//
// The firmware sources compile into one shared library with display and
// hardware stubs. The C side draws through the real plot.c and records every
// display operation. The Rust side draws with the port and calls the same C
// leaf functions for what other tasks own: cell primitives and glyphs, the
// formatter, the math and the font and icon tables. A difference between the
// two records is therefore a difference in what the plot decides to draw.
#include <float.h>
#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "tests/host/stubs/hal.h"

// The frame comparison needs single precision arithmetic as written, and the
// unsigned char and one-byte enums of the ARM compiler.
_Static_assert(FLT_EVAL_METHOD == 0, "float expressions evaluate in float");
_Static_assert((char)-1 > 0, "build with -funsigned-char");
enum t08b_short_enum { T08B_SHORT_ENUM };
_Static_assert(sizeof(enum t08b_short_enum) == 1, "build with -fshort-enums");

#define _base_sequential_stream_methods \
  size_t (*write)(void *, const uint8_t *, size_t); \
  size_t (*read)(void *, uint8_t *, size_t); \
  msg_t (*put)(void *, uint8_t); \
  msg_t (*get)(void *);

// The firmware's chconf.h:527; without it every %f prints as "f".
#define CHPRINTF_USE_FLOAT TRUE

// What chprintf.c takes from the ChibiOS stream headers.
struct t08b_vmt { _base_sequential_stream_methods };
#define streamPut(ip, b) ((*(const struct t08b_vmt *const *)(ip))->put((ip), (b)))
typedef struct { const struct t08b_vmt *vmt; uint8_t *buffer; size_t size, eos, offset; } MemoryStream;
static void msObjectInit(MemoryStream *msp, uint8_t *buffer, size_t size, size_t eos);

#define EXPORT __attribute__((visibility("default")))

#ifdef NANOVNA_F303
#undef STM32_I2C1_CLOCK
#endif

#define main firmware_main
#include "common.c"
#include "data_storage.c"
// The plot calls update_backup_data(); record the call instead.
#define update_backup_data firmware_update_backup_data
#include "main.c"
#undef update_backup_data
#include "plot.c"
#include "chprintf.c"
#include "vna_math.c"
#include "fonts/Font5x7.c"
#if _USE_FONT_ == 1
#include "fonts/Font6x10.c"
#elif _USE_FONT_ == 2
#include "fonts/Font7x11b.c"
#else
#error "font"
#endif
#undef main

static void msObjectInit(MemoryStream *msp, uint8_t *buffer, size_t size, size_t eos) {
  (void)msp; (void)buffer; (void)size; (void)eos;
}
// The external definition of a C99 inline function in nanovna.h.
extern inline freq_t get_sweep_frequency(uint16_t type);

// -------- The record of display operations --------
enum { OP_CELL = 1, OP_FILL, OP_TEXT, OP_BITMAP, OP_BACKUP };

static uint16_t g_log[1 << 22];
static size_t g_len;

static void put_word(uint32_t word) {
  if (g_len >= sizeof(g_log) / sizeof(g_log[0])) abort();
  g_log[g_len++] = (uint16_t)word;
}

// -------- Display --------
pixel_t spi_buffer[SPI_BUFFER_SIZE];
pixel_t foreground_color;
pixel_t background_color;
// The H4 has one font for normal and small text, and no lcd_set_font.
#if _USE_FONT_ != _USE_SMALL_FONT_
static int g_font = FONT_NORMAL;
void lcd_set_font(int type) { g_font = type; }
#define TEXT_IS_SMALL (g_font == FONT_SMALL)
#else
#define TEXT_IS_SMALL 1
#endif

void lcd_set_foreground(uint16_t i) { foreground_color = GET_PALTETTE_COLOR(i); }
void lcd_set_background(uint16_t i) { background_color = GET_PALTETTE_COLOR(i); }
void lcd_set_colors(uint16_t fg, uint16_t bg) { lcd_set_foreground(fg); lcd_set_background(bg); }
void lcd_fill(int x, int y, int w, int h) {
  put_word(OP_FILL); put_word(x); put_word(y); put_word(w); put_word(h); put_word(background_color);
}
void lcd_clear_screen(void) { lcd_fill(0, 0, LCD_WIDTH, LCD_HEIGHT); }
void lcd_bulk(int x, int y, int w, int h) {
  put_word(OP_CELL); put_word(x); put_word(y); put_word(w); put_word(h);
  for (int i = 0; i < w * h; i++) put_word(spi_buffer[i]);
}
void (lcd_bulk_continue)(int x, int y, int w, int h) { lcd_bulk(x, y, w, h); }
pixel_t *(lcd_get_cell_buffer)(void) { return spi_buffer; }
void lcd_bulk_finish(void) {}
void lcd_blitBitmap(uint16_t x, uint16_t y, uint16_t w, uint16_t h, const uint8_t *bits) {
  size_t n = (size_t)h * ((w + 7) / 8);
  put_word(OP_BITMAP); put_word(x); put_word(y); put_word(w); put_word(h);
  put_word(foreground_color); put_word(background_color); put_word(n);
  for (size_t i = 0; i < n; i++) put_word(bits[i]);
}
static void put_text(int x, int y, const uint8_t *text, size_t n) {
  put_word(OP_TEXT); put_word(x); put_word(y); put_word(foreground_color); put_word(background_color);
  put_word(TEXT_IS_SMALL); put_word(n);
  for (size_t i = 0; i < n; i++) put_word(text[i]);
}
typedef struct {
  const struct t08b_vmt *vmt;
  uint8_t data[256];
  size_t n;
} textStream;
static msg_t text_put(void *ip, uint8_t c) {
  textStream *s = ip;
  if (s->n < sizeof(s->data)) s->data[s->n++] = c;
  return MSG_OK;
}
static const struct t08b_vmt text_vmt = {NULL, NULL, text_put, NULL};
int lcd_printf(int x, int y, const char *fmt, ...) {
  textStream s = {&text_vmt, {0}, 0};
  va_list ap;
  va_start(ap, fmt);
  int n = chvprintf_lcd((BaseSequentialStream *)(void *)&s, fmt, ap);
  va_end(ap);
  put_text(x, y, s.data, s.n);
  return n;
}
void update_backup_data(void) { put_word(OP_BACKUP); }

// -------- Hardware that the state setters call but the plot does not --------
systime_t host_systime;
GPIO_TypeDef host_gpioc;
RTC_TypeDef host_rtc;
const USBConfig usbcfg = {0};
USBDriver USBD1 = {0};
SerialUSBConfig serusbcfg = {&USBD1};
SerialUSBDriver SDU1 = {0, &serusbcfg, 0, 0};
SerialUSBDriver SD1 = {0, &serusbcfg, 0, 0};
uint8_t touch_cal_status;
uint8_t operation_requested;
static int16_t g_vbat;
int16_t adc_vbat_read(void) { return g_vbat; }
void host_wfi_hook(void) {}
void ui_message_box(const char *h, const char *t, uint32_t d) { (void)h; (void)t; (void)d; }
void apply_VNA_mode(uint16_t idx, vna_mode_ops op) { (void)idx; (void)op; }

// -------- State --------
EXPORT size_t t08b_config_size(void) { return sizeof(config); }
EXPORT size_t t08b_props_size(void) { return sizeof(current_props); }

EXPORT void t08b_reset(void) {
  memset(trace_index, 0, sizeof(trace_index));
  memset(markmap, 0, sizeof(markmap));
  redraw_request = 0;
  area_width = AREA_WIDTH_NORMAL;
  area_height = AREA_HEIGHT_NORMAL;
  grid_offset = 0;
  grid_width = 0;
  last_vbat = 0;
  enabled_store_trace = 0;
  memset(stored_traces_points, 0, sizeof(stored_traces_points));
  foreground_color = 0;
  background_color = 0;
#if _USE_FONT_ != _USE_SMALL_FONT_
  g_font = FONT_NORMAL;
#endif
  g_len = 0;
}

EXPORT void t08b_load(const uint8_t *cfg, const uint8_t *props, const float *samples,
                      uint16_t slot, uint8_t smooth, int16_t vbat) {
  memcpy(&config, cfg, sizeof(config));
  memcpy(&current_props, props, sizeof(current_props));
  memcpy(measured, samples, sizeof(measured));
  lastsaveid = slot;
  smooth_factor = smooth;
  g_vbat = vbat;
}

EXPORT void t08b_measured(const float *samples) { memcpy(measured, samples, sizeof(measured)); }
EXPORT void t08b_set_vbat(int16_t vbat) { g_vbat = vbat; }
EXPORT void t08b_props_out(uint8_t *props) { memcpy(props, &current_props, sizeof(current_props)); }
EXPORT const uint16_t *t08b_log(size_t *len) { *len = g_len; return g_log; }
EXPORT void t08b_log_clear(void) { g_len = 0; }

// -------- The operations under test --------
EXPORT void t08b_update_frequencies(void) { update_frequencies(); }
EXPORT void t08b_request(uint16_t mask) { request_to_redraw(mask); }
EXPORT uint16_t t08b_requests(void) { return redraw_request; }
EXPORT void t08b_draw_all(void) { draw_all(); }
EXPORT void t08b_redraw_marker(int marker) { redraw_marker(marker); }
EXPORT void t08b_set_marker_index(int marker, int index) { set_marker_index(marker, index); }
EXPORT void t08b_marker_search(void) { marker_search(); }
EXPORT void t08b_marker_search_dir(int from, int dir) { marker_search_dir(from, dir); }
EXPORT int t08b_nearest(int x, int y, int t) { return search_nearest_index(x, y, t); }
EXPORT int t08b_distance(int t, int index, int x, int y) { return distance_to_index(t, index, x, y); }
EXPORT void t08b_toggle_store(void) { toogleStoredTrace(0); }
EXPORT void t08b_set_trace_scale(int t, float scale) { set_trace_scale(t, scale); }
EXPORT void t08b_set_trace_refpos(int t, float refpos) { set_trace_refpos(t, refpos); }
EXPORT void t08b_set_trace_enable(int t, int enable) { set_trace_enable(t, enable != 0); }
// The console's color command writes the entry and asks for a full redraw.
EXPORT void t08b_set_palette(int i, int color) {
  config._lcd_palette[i] = color;
  request_to_redraw(REDRAW_ALL);
}
EXPORT void t08b_set_area(int w, int h) { set_area_size(w, h); }
EXPORT void t08b_menu_cells(void) { request_to_draw_cells_behind_menu(); }
EXPORT void t08b_battery_redraw(void) { request_battery_redraw(); }
// The value of a trace type at a point, as the plot computes it.
EXPORT float t08b_value(int type, int channel, int index) {
  get_value_cb_t value = trace_info_list[type].get_value_cb;
  return value ? value(index, measured[channel][index]) : 0.0f;
}
EXPORT void t08b_trace_default(int type, float *refpos, float *scale) {
  *refpos = trace_info_list[type].refpos;
  *scale = trace_info_list[type].scale_unit;
}
EXPORT const char *t08b_type_name(int type, int smith) { return get_trace_typename(type, smith); }
EXPORT const char *t08b_smith_name(int format) { return get_smith_format_names(format); }

// -------- Leaf functions for the Rust side --------
EXPORT void t08b_cell_clear(uint16_t *cell, uint16_t color) {
  for (int i = 0; i < CELLWIDTH * CELLHEIGHT; i++) cell[i] = color;
}
EXPORT void t08b_cell_line(uint16_t *cell, int x0, int y0, int x1, int y1, uint16_t color) {
  cell_buffer = cell;
  cell_drawline(x0, y0, x1, y1, color);
}
EXPORT void t08b_cell_bitmap(uint16_t *cell, int x, int y, uint32_t w, uint32_t h,
                             const uint8_t *bits, uint16_t color) {
  cell_buffer = cell;
  foreground_color = color;
  cell_blit_bitmap(x, y, w, h, bits);
}
EXPORT int t08b_cell_glyph(uint16_t *cell, int small, int x, int y, int ch, uint16_t color,
                           uint16_t shadow) {
  cell_buffer = cell;
  foreground_color = color;
  config._lcd_palette[LCD_TXT_SHADOW_COLOR] = shadow;
#if _USE_FONT_ != _USE_SMALL_FONT_
  return small ? put_small(x, y, ch) : put_normal(x, y, ch);
#else
  (void)small;
  return put_normal(x, y, ch);
#endif
}

typedef struct {
  char kind;  // 'i' integer, 'f' float, 's' string
  uint32_t integer;
  float number;
  const char *string;
} t08b_arg;

// A call of the C formatter with arguments of run-time types: each position
// branches on its type, so every call site passes the types C would pass.
static int chvprintf_text(textStream *out, const char *pattern, int separator, int unused, ...) {
  va_list ap;
  va_start(ap, unused);
  int n = chvprintf_sep((BaseSequentialStream *)(void *)out, pattern, ap, separator);
  va_end(ap);
  return n;
}

#define CALL(...) chvprintf_text(&stream, pattern, separator, __VA_ARGS__)
#define AT3(...) (count <= 3 ? CALL(__VA_ARGS__)              \
   : args[3].kind == 'f' ? CALL(__VA_ARGS__, (double)args[3].number) \
   : args[3].kind == 's' ? CALL(__VA_ARGS__, args[3].string)  \
                         : CALL(__VA_ARGS__, args[3].integer))
#define AT2(...) (count <= 2 ? CALL(__VA_ARGS__)              \
   : args[2].kind == 'f' ? AT3(__VA_ARGS__, (double)args[2].number) \
   : args[2].kind == 's' ? AT3(__VA_ARGS__, args[2].string)   \
                         : AT3(__VA_ARGS__, args[2].integer))
#define AT1(...) (count <= 1 ? CALL(__VA_ARGS__)              \
   : args[1].kind == 'f' ? AT2(__VA_ARGS__, (double)args[1].number) \
   : args[1].kind == 's' ? AT2(__VA_ARGS__, args[1].string)   \
                         : AT2(__VA_ARGS__, args[1].integer))

EXPORT int t08b_format(uint8_t *bytes, size_t *size, const char *pattern, const t08b_arg *args,
                       int count, int separator) {
  textStream stream = {&text_vmt, {0}, 0};
  if (count > 4) abort();
  int n = count == 0 ? CALL(0)
          : args[0].kind == 'f' ? AT1(0, (double)args[0].number)
          : args[0].kind == 's' ? AT1(0, args[0].string)
                                : AT1(0, args[0].integer);
  memcpy(bytes, stream.data, stream.n);
  *size = stream.n;
  return n;
}

EXPORT float t08b_sqrtf(float x) { return vna_sqrtf(x); }
EXPORT float t08b_log10f_x_10(float x) { return vna_log10f_x_10(x); }
EXPORT float t08b_atan2f_deg(float y, float x) { return vna_atan2f_deg(y, x); }
EXPORT int32_t t08b_f32_to_i32(float x) { return (int32_t)x; }
EXPORT const uint8_t *t08b_markers(size_t *len) {
  *len = sizeof(marker_bitmap);
  return marker_bitmap;
}
EXPORT const uint8_t *t08b_reference(size_t *len) {
  *len = sizeof(reference_bitmap);
  return reference_bitmap;
}
