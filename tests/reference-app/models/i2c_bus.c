/* I2C bus trace and codec decode. See i2c_bus.h. */
#include "i2c_bus.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void append(i2c_bus *b, const char *fmt, ...) {
  char tmp[256];
  va_list ap;
  va_start(ap, fmt);
  int n = vsnprintf(tmp, sizeof tmp, fmt, ap);
  va_end(ap);
  if (n < 0 || (size_t)n >= sizeof tmp) { fputs("i2c_bus: trace line too long\n", stderr); abort(); }
  if (b->len + (size_t)n + 1 > b->cap) {
    size_t c = b->cap ? b->cap : 65536;
    while (c < b->len + (size_t)n + 1) c *= 2;
    char *t = realloc(b->text, c);
    if (!t) { fputs("i2c_bus: out of memory\n", stderr); abort(); }
    b->text = t;
    b->cap = c;
  }
  memcpy(b->text + b->len, tmp, (size_t)n + 1);
  b->len += (size_t)n;
}

void i2c_bus_init(i2c_bus *b) {
  memset(b, 0, sizeof *b);
  b->codec_input = -1;
}

void i2c_bus_free(i2c_bus *b) {
  free(b->text);
  memset(b, 0, sizeof *b);
}

static int route_to_input(uint8_t r37) {
  int in1 = (r37 >> 6) & 3, in3 = (r37 >> 2) & 3;
  if (in3 && !in1) return 0;
  if (in1 && !in3) return 1;
  return -1;
}

void i2c_bus_write(i2c_bus *b, uint64_t tick, uint8_t addr7, const uint8_t *w, size_t n) {
  b->writes++;
  append(b, "%llu W %02X", (unsigned long long)tick, (unsigned)addr7);
  for (size_t i = 0; i < n; i++) append(b, " %02X", (unsigned)w[i]);
  if (addr7 == I2C_BUS_CODEC_ADDR && n >= 2) {
    /* First byte: register address; the rest go to consecutive registers. */
    for (size_t i = 1; i < n; i++) {
      unsigned reg = (unsigned)w[0] + (unsigned)(i - 1);
      if (reg == 0) {
        b->codec_page = w[i];
        append(b, " | page=%u", b->codec_page);
      } else if (b->codec_page == 1 && reg == 0x37) {
        b->codec_input = route_to_input(w[i]);
        append(b, " | p1r37=%02X input=%d", (unsigned)w[i], b->codec_input);
      }
    }
  }
  append(b, "\n");
}

int i2c_bus_codec_input(const i2c_bus *b) { return b->codec_input; }
