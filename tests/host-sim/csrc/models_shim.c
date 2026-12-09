/* Opaque-handle C shim over the shared plain-C bus models.
 * Isolates Rust FFI from C struct layout changes (e.g. when max_bytes or
 * H4 panel dimensions are added to tests/sim-models/) and keeps the 153 KiB
 * framebuffer off the Rust stack. */
#include "cdc_pipe.h"
#include "flash.h"
#include "i2c_bus.h"
#include "lcd_ili9341.h"
#include "si5351_decode.h"
#include "tone_dut.h"

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

/* ---- Si5351 register decoder ---- */
si5351_decode *shim_si5351_new(uint32_t xtal_hz) {
  si5351_decode *s = (si5351_decode *)calloc(1u, sizeof *s);
  if (s) si5351_decode_init(s, xtal_hz);
  return s;
}
void shim_si5351_free(si5351_decode *s) { free(s); }
void shim_si5351_set_xtal(si5351_decode *s, uint32_t xtal_hz) { si5351_decode_set_xtal(s, xtal_hz); }
void shim_si5351_write(si5351_decode *s, const uint8_t *b, size_t n) { si5351_decode_write(s, b, n); }
uint8_t shim_si5351_read_reg(const si5351_decode *s, uint8_t reg) { return si5351_decode_read_reg(s, reg); }
double shim_si5351_pll_hz(const si5351_decode *s, unsigned pll) { return si5351_decode_pll_hz(s, pll); }
double shim_si5351_clk_hz(const si5351_decode *s, unsigned clk) { return si5351_decode_clk_hz(s, clk); }
void shim_si5351_vna(const si5351_decode *s, double *rf_hz, double *if_hz,
                     int64_t *if_num, uint64_t *if_den,
                     uint8_t *mul_tx, uint8_t *mul_lo, int *valid) {
  si5351_vna_state v;
  si5351_decode_vna(s, &v);
  *rf_hz = v.rf_hz;
  *if_hz = v.if_hz;
  *if_num = v.if_num;
  *if_den = v.if_den;
  *mul_tx = v.mul_tx;
  *mul_lo = v.mul_lo;
  *valid = v.valid;
}

/* ---- I2C bus + TLV320AIC3204 codec decode ---- */
i2c_bus *shim_i2c_new(size_t max_bytes) {
  i2c_bus *b = (i2c_bus *)calloc(1u, sizeof *b);
  if (b) {
    i2c_bus_init(b);
    b->max_bytes = max_bytes;
  }
  return b;
}
void shim_i2c_free(i2c_bus *b) { if (b) { i2c_bus_free(b); free(b); } }
void shim_i2c_write(i2c_bus *b, uint64_t tick, uint8_t addr7, const uint8_t *w, size_t n) {
  i2c_bus_write(b, tick, addr7, w, n);
}
int shim_i2c_codec_input(const i2c_bus *b) { return i2c_bus_codec_input(b); }
const char *shim_i2c_error(const i2c_bus *b) { return b->error; }
const char *shim_i2c_trace(const i2c_bus *b, size_t *len) { *len = b->len; return b->text; }
uint64_t shim_i2c_writes(const i2c_bus *b) { return (uint64_t)b->writes; }

/* ---- ILI9341 LCD panel ---- */
lcd_ili9341 *shim_lcd_new(int madctl_expected, size_t max_bytes) {
  lcd_ili9341 *m = (lcd_ili9341 *)calloc(1u, sizeof *m);
  if (m) {
    lcd_ili9341_init(m);
    m->madctl_expected = madctl_expected;
    m->max_bytes = max_bytes;
  }
  return m;
}
void shim_lcd_free(lcd_ili9341 *m) { if (m) { lcd_ili9341_free(m); free(m); } }
uint8_t shim_lcd_xfer(lcd_ili9341 *m, uint64_t tick, int dc, uint8_t mosi) {
  return lcd_ili9341_xfer(m, tick, dc, mosi);
}
void shim_lcd_deselect(lcd_ili9341 *m) { lcd_ili9341_deselect(m); }
void shim_lcd_reset(lcd_ili9341 *m) { lcd_ili9341_reset(m); }
size_t shim_lcd_width(const lcd_ili9341 *m) { (void)m; return LCD_ILI9341_WIDTH; }
size_t shim_lcd_height(const lcd_ili9341 *m) { (void)m; return LCD_ILI9341_HEIGHT; }
size_t shim_lcd_frame_len(const lcd_ili9341 *m) {
  (void)m;
  return (size_t)LCD_ILI9341_WIDTH * (size_t)LCD_ILI9341_HEIGHT * 2u;
}
void shim_lcd_frame_bytes(const lcd_ili9341 *m, uint8_t *out) { lcd_ili9341_frame_bytes(m, out); }
const char *shim_lcd_error(const lcd_ili9341 *m) { return m->error; }
const char *shim_lcd_trace(const lcd_ili9341 *m, size_t *len) { *len = m->len; return m->text; }
uint64_t shim_lcd_commands(const lcd_ili9341 *m) { return (uint64_t)m->commands; }
uint64_t shim_lcd_pixels_written(const lcd_ili9341 *m) { return (uint64_t)m->pixels_written; }

/* ---- Tone DUT ---- */
void shim_tone_dut_fill(double refl_mag, double trans_mag, int16_t *dst, unsigned frames,
                        int input, double f_rf_hz, uint32_t f_if_hz, uint32_t fs_hz, uint64_t first) {
  tone_dut d = {refl_mag, trans_mag};
  tone_dut_fill(&d, dst, frames, input, f_rf_hz, f_if_hz, fs_hz, first);
}

/* ---- Flash (tests/sim-models 658fa92 API: half-word programs count, no trace/tick/free) ---- */
flash_model *shim_flash_new(uint8_t *mem, uint32_t base, uint32_t size, uint32_t pagesize) {
  flash_model *f = (flash_model *)calloc(1u, sizeof *f);
  if (f) flash_model_init(f, mem, base, size, pagesize);
  return f;
}
void shim_flash_free(flash_model *f) { free(f); }
int shim_flash_erase_page(flash_model *f, uint32_t addr) {
  return flash_model_erase_page(f, addr);
}
int shim_flash_program(flash_model *f, uint32_t addr, const uint16_t *src, uint32_t count) {
  return flash_model_program(f, addr, src, count);
}
uint64_t shim_flash_erases(const flash_model *f) { return (uint64_t)f->erases; }
uint64_t shim_flash_programs(const flash_model *f) { return (uint64_t)f->programs; }
uint64_t shim_flash_errors(const flash_model *f) { return (uint64_t)f->errors; }

/* ---- CDC pipe ---- */
cdc_pipe *shim_cdc_new(size_t max_bytes) {
  cdc_pipe *p = (cdc_pipe *)calloc(1u, sizeof *p);
  if (p) {
    cdc_pipe_init(p);
    p->max_bytes = max_bytes;
  }
  return p;
}
void shim_cdc_free(cdc_pipe *p) { if (p) { cdc_pipe_free(p); free(p); } }
void shim_cdc_host_send(cdc_pipe *p, const uint8_t *b, size_t n) { cdc_pipe_host_send(p, b, n); }
size_t shim_cdc_rx_available(const cdc_pipe *p) { return cdc_pipe_rx_available(p); }
size_t shim_cdc_device_read(cdc_pipe *p, uint8_t *b, size_t n) { return cdc_pipe_device_read(p, b, n); }
void shim_cdc_device_write(cdc_pipe *p, const uint8_t *b, size_t n) { cdc_pipe_device_write(p, b, n); }
void shim_cdc_rx_reset(cdc_pipe *p) { cdc_pipe_rx_reset(p); }
const char *shim_cdc_error(const cdc_pipe *p) { return p->error; }
const uint8_t *shim_cdc_tx(const cdc_pipe *p, size_t *len) { *len = p->tx_len; return p->tx; }
size_t shim_cdc_total_bytes(const cdc_pipe *p) { return p->rx_len + p->tx_len; }
