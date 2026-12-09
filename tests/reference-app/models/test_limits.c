/* Byte limits of the growing models (review R26, finding 1).
 *
 * For each model: the default limit after init, a write exactly at the limit
 * accepted, the first write past it dropped with `error` latched, every later
 * write dropped (no hole in the record, no partial last line), and capacity
 * never above max_bytes. Host flags; built and run by run.sh check. */
#include <stdio.h>
#include <string.h>

#include "cdc_pipe.h"
#include "i2c_bus.h"
#include "lcd_ili9341.h"

static int failures, checks;
#define CHECK(c)                                                       \
  do {                                                                 \
    checks++;                                                          \
    if (!(c)) {                                                        \
      fprintf(stderr, "test_limits.c:%d: failed: %s\n", __LINE__, #c); \
      failures++;                                                      \
    }                                                                  \
  } while (0)

static const uint8_t bytes[17] = "0123456789abcdef";

static void cdc_receive(void) {
  cdc_pipe p;
  cdc_pipe_init(&p);
  CHECK(p.max_bytes == SIM_MODEL_MAX_BYTES && p.error == NULL);
  p.max_bytes = 8;
  cdc_pipe_host_send(&p, bytes, 5);
  CHECK(p.rx_len == 5 && p.error == NULL);
  cdc_pipe_host_send(&p, bytes, 4); /* 9 > 8 */
  CHECK(p.rx_len == 5 && p.error != NULL && strstr(p.error, "receive queue") != NULL);
  const char *first = p.error;
  cdc_pipe_host_send(&p, bytes, 1); /* fits, but follows the error */
  CHECK(p.rx_len == 5 && p.error == first);
  cdc_pipe_device_write(&p, bytes, 1); /* the other direction stops too */
  CHECK(p.tx_len == 0);
  uint8_t r[16];
  CHECK(cdc_pipe_device_read(&p, r, sizeof r) == 5 && memcmp(r, bytes, 5) == 0);
  CHECK(p.rx_cap <= p.max_bytes);
  cdc_pipe_free(&p);
}

static void cdc_transcript(void) {
  cdc_pipe p;
  cdc_pipe_init(&p);
  p.max_bytes = 8;
  cdc_pipe_device_write(&p, bytes, 8); /* exactly the limit */
  CHECK(p.tx_len == 8 && p.error == NULL);
  cdc_pipe_device_write(&p, bytes, 1);
  CHECK(p.tx_len == 8 && p.error != NULL && strstr(p.error, "transcript") != NULL);
  cdc_pipe_free(&p);

  cdc_pipe_init(&p);
  p.max_bytes = 8;
  cdc_pipe_device_write(&p, bytes, 9); /* one write larger than the limit */
  CHECK(p.tx_len == 0 && p.error != NULL);
  cdc_pipe_free(&p);

  cdc_pipe_init(&p);
  p.max_bytes = 5000;
  for (int i = 0; i < 1000; i++) cdc_pipe_device_write(&p, bytes, 7);
  CHECK(p.error != NULL && p.tx_len == 714u * 7u && p.tx_cap <= 5000);
  cdc_pipe_free(&p);
}

static void i2c_trace(void) {
  static const uint8_t page1[] = {0x00, 0x01}, route_in1r[] = {0x37, 0x40};
  i2c_bus b;
  i2c_bus_init(&b);
  CHECK(b.max_bytes == SIM_MODEL_MAX_BYTES && b.error == NULL);
  i2c_bus_write(&b, 1, I2C_BUS_CODEC_ADDR, page1, sizeof page1);
  size_t one = b.len;
  CHECK(one > 0 && b.error == NULL && b.text[one - 1] == '\n');
  char kept[256];
  snprintf(kept, sizeof kept, "%s", b.text);
  b.max_bytes = one + 12; /* the next line is longer than 11 bytes */
  i2c_bus_write(&b, 2, I2C_BUS_CODEC_ADDR, route_in1r, sizeof route_in1r);
  CHECK(b.error != NULL && strstr(b.error, "max_bytes") != NULL);
  CHECK(b.len == one && strcmp(b.text, kept) == 0); /* no partial line */
  CHECK(i2c_bus_codec_input(&b) == 1);              /* the decode goes on */
  i2c_bus_write(&b, 3, 0x60, page1, sizeof page1);
  CHECK(b.len == one && b.writes == 3);
  i2c_bus_free(&b);

  i2c_bus_init(&b);
  b.max_bytes = 3;
  i2c_bus_write(&b, 1, I2C_BUS_CODEC_ADDR, page1, sizeof page1);
  CHECK(b.error != NULL && b.len == 0 && b.cap <= 3);
  i2c_bus_free(&b);
}

static void lcd_command(lcd_ili9341 *m, uint64_t tick, uint8_t cmd, const uint8_t *p, int n) {
  lcd_ili9341_xfer(m, tick, 0, cmd);
  for (int i = 0; i < n; i++) lcd_ili9341_xfer(m, tick, 1, p[i]);
  lcd_ili9341_deselect(m);
}

static void lcd_trace(void) {
  static const uint8_t caset[] = {0x00, 0x00, 0x01, 0x3F};
  lcd_ili9341 m;
  lcd_ili9341_init(&m);
  CHECK(m.max_bytes == SIM_MODEL_MAX_BYTES && m.error == NULL);
  lcd_command(&m, 7, 0x11, NULL, 0); /* "7 11\n" */
  CHECK(m.len == 5 && m.error == NULL && strcmp(m.text, "7 11\n") == 0);
  m.max_bytes = m.len + 1 + 10; /* "8 2A 00 00 01 3F\n" is 17 bytes */
  lcd_command(&m, 8, 0x2A, caset, 4);
  CHECK(m.error != NULL && strstr(m.error, "max_bytes") != NULL);
  CHECK(m.len == 5 && strcmp(m.text, "7 11\n") == 0); /* no partial line */
  CHECK(m.col0 == 0 && m.col1 == 0x13F);              /* the panel still obeys */
  lcd_command(&m, 9, 0x29, NULL, 0);
  CHECK(m.len == 5);
  lcd_ili9341_free(&m);
}

int main(void) {
  cdc_receive();
  cdc_transcript();
  i2c_trace();
  lcd_trace();
  if (failures) {
    fprintf(stderr, "test_limits: %d of %d checks failed\n", failures, checks);
    return 1;
  }
  printf("model limits: %d checks passed (cdc_pipe, i2c_bus, lcd_ili9341)\n", checks);
  return 0;
}
