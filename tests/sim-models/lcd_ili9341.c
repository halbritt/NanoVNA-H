/* ILI9341 panel subset. See lcd_ili9341.h. */
#include "lcd_ili9341.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CMD_RDDID 0x04
#define CMD_CASET 0x2A
#define CMD_RASET 0x2B
#define CMD_RAMWR 0x2C
#define CMD_RAMRD 0x2E
#define CMD_MADCTL 0x36

static void append(lcd_ili9341 *m, const char *fmt, ...) {
  char tmp[256];
  if (m->error) return; /* the trace stops at the first failure */
  va_list ap;
  va_start(ap, fmt);
  int n = vsnprintf(tmp, sizeof tmp, fmt, ap);
  va_end(ap);
  if (n < 0 || (size_t)n >= sizeof tmp) {
    m->error = "lcd_ili9341: trace line too long";
    return;
  }
  size_t k = (size_t)n;
  if (k + 1 > m->max_bytes || m->len > m->max_bytes - k - 1) {
    m->error = "lcd_ili9341: trace reached max_bytes";
    return;
  }
  if (m->len + k + 1 > m->cap) {
    size_t c = m->cap ? m->cap : (m->max_bytes < 4096 ? m->max_bytes : 4096);
    while (c < m->len + k + 1) c = c > m->max_bytes / 2 ? m->max_bytes : c * 2;
    char *t = realloc(m->text, c);
    if (!t) {
      m->error = "lcd_ili9341: out of memory";
      return;
    }
    m->text = t;
    m->cap = c;
  }
  memcpy(m->text + m->len, tmp, k + 1);
  m->len += k;
}

/* CRC-32 (IEEE 802.3, reflected, init and final xor 0xFFFFFFFF), bytewise. */
static uint32_t crc32_byte(uint32_t crc, uint8_t b) {
  crc ^= b;
  for (int k = 0; k < 8; k++) crc = (crc >> 1) ^ (0xEDB88320u & (0u - (crc & 1u)));
  return crc;
}

/* Address window after reset: the ILI9341 defaults (portrait, 240 x 320). */
static void default_window(lcd_ili9341 *m) {
  m->col0 = 0;
  m->col1 = 0x00EF;
  m->row0 = 0;
  m->row1 = 0x013F;
}

void lcd_ili9341_init(lcd_ili9341 *m) {
  memset(m, 0, sizeof *m);
  m->madctl_expected = -1;
  m->max_bytes = SIM_MODEL_MAX_BYTES;
  default_window(m);
}

void lcd_ili9341_free(lcd_ili9341 *m) {
  free(m->text);
  m->text = NULL;
  m->len = m->cap = 0;
}

/* Write the trace line of the command in progress, if any. */
static void end_command(lcd_ili9341 *m) {
  if (!m->have_cmd) return;
  m->have_cmd = 0;
  if (m->cmd == CMD_RAMWR || m->cmd == CMD_RAMRD) {
    append(m, "%llu %02X x=%u..%u y=%u..%u px=%u crc=%08x\n", (unsigned long long)m->cmd_tick,
           (unsigned)m->cmd, (unsigned)m->col0, (unsigned)m->col1, (unsigned)m->row0,
           (unsigned)m->row1, (unsigned)m->pixels, (unsigned)(m->crc ^ 0xFFFFFFFFu));
    return;
  }
  size_t start = m->len;
  const char *before = m->error;
  append(m, "%llu %02X", (unsigned long long)m->cmd_tick, (unsigned)m->cmd);
  uint32_t listed = m->nparam < LCD_ILI9341_MAX_LISTED_PARAMS ? m->nparam : LCD_ILI9341_MAX_LISTED_PARAMS;
  for (uint32_t i = 0; i < listed; i++) append(m, " %02X", (unsigned)m->params[i]);
  if (m->nparam > listed) append(m, " +%u", (unsigned)(m->nparam - listed));
  append(m, "\n");
  if (m->error && !before && m->text) m->text[m->len = start] = 0; /* no partial last line */
}

static void advance(lcd_ili9341 *m) {
  if (++m->cx > m->col1) {
    m->cx = m->col0;
    if (++m->cy > m->row1) m->cy = m->row0;
  }
}

static uint16_t pixel_at(const lcd_ili9341 *m) {
  if (m->cx < LCD_ILI9341_WIDTH && m->cy < LCD_ILI9341_HEIGHT) return m->fb[m->cy][m->cx];
  return 0;
}

uint8_t lcd_ili9341_xfer(lcd_ili9341 *m, uint64_t tick, int dc, uint8_t mosi) {
  if (!dc) {
    end_command(m);
    m->have_cmd = 1;
    m->cmd = mosi;
    m->cmd_tick = tick;
    m->nparam = 0;
    m->pixels = 0;
    m->crc = 0xFFFFFFFFu;
    m->commands++;
    if (mosi == CMD_RAMWR || mosi == CMD_RAMRD) {
      m->cx = m->col0;
      m->cy = m->row0;
      m->pix_half = 0;
      m->rd_bytes = 0;
    }
    return 0;
  }
  if (!m->have_cmd) return 0; /* data with no command: ignored */
  switch (m->cmd) {
  case CMD_RAMWR:
    m->crc = crc32_byte(m->crc, mosi);
    if (!m->pix_half) {
      m->pix_hi = mosi;
      m->pix_half = 1;
      return 0;
    }
    m->pix_half = 0;
    if (m->cx < LCD_ILI9341_WIDTH && m->cy < LCD_ILI9341_HEIGHT)
      m->fb[m->cy][m->cx] = (uint16_t)(((unsigned)m->pix_hi << 8) | mosi);
    m->pixels++;
    m->pixels_written++;
    advance(m);
    return 0;
  case CMD_RAMRD: {
    if (m->rd_bytes++ == 0) return 0; /* dummy byte */
    uint16_t c = pixel_at(m);
    uint8_t out;
    switch ((m->rd_bytes - 2) % 3) {
    case 0: out = (uint8_t)((c >> 8) & 0xF8); break;
    case 1: out = (uint8_t)((c >> 3) & 0xFC); break;
    default:
      out = (uint8_t)((c << 3) & 0xF8);
      m->pixels++;
      advance(m);
      break;
    }
    m->crc = crc32_byte(m->crc, out);
    return out;
  }
  default:
    break;
  }
  if (m->nparam < LCD_ILI9341_MAX_LISTED_PARAMS) m->params[m->nparam] = mosi;
  m->nparam++;
  if ((m->cmd == CMD_CASET || m->cmd == CMD_RASET) && m->nparam == 4) {
    uint16_t a = (uint16_t)((m->params[0] << 8) | m->params[1]);
    uint16_t b = (uint16_t)((m->params[2] << 8) | m->params[3]);
    if (m->cmd == CMD_CASET) { m->col0 = a; m->col1 = b; }
    else { m->row0 = a; m->row1 = b; }
  }
  if (m->cmd == CMD_MADCTL && m->nparam == 1) {
    m->madctl = mosi;
    if (m->madctl_expected >= 0 && mosi != (uint8_t)m->madctl_expected && !m->error)
      m->error = "lcd_ili9341: MADCTL written with a value that slice 1 does not model";
  }
  return 0; /* RDDID and everything else read as zero */
}

void lcd_ili9341_deselect(lcd_ili9341 *m) { end_command(m); }

void lcd_ili9341_reset(lcd_ili9341 *m) {
  end_command(m);
  default_window(m);
  m->madctl = 0;
}

void lcd_ili9341_frame_bytes(const lcd_ili9341 *m, uint8_t *out) {
  for (int y = 0; y < LCD_ILI9341_HEIGHT; y++)
    for (int x = 0; x < LCD_ILI9341_WIDTH; x++) {
      uint16_t c = m->fb[y][x];
      *out++ = (uint8_t)(c >> 8);
      *out++ = (uint8_t)(c & 0xFF);
    }
}
