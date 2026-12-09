/* ILI9341 panel subset on the SPI bus, with the D/C line.
 *
 * Bus-level model for the whole-application host oracle (T12a). Plain C: no
 * firmware header, no global state, no enum types.
 *
 * Modelled: CASET (2A), RASET (2B), RAMWR (2C), RAMRD (2E) and RDDID (04). The
 * framebuffer holds what RAMWR received: 2 bytes per pixel, first byte high
 * (R5 G6 B5), at the column and row that CASET and RASET address. MADCTL (36)
 * and every other command are recorded in the trace but change nothing, so the
 * framebuffer is panel memory as addressed, not the visible orientation.
 * MADCTL is checked instead: a write of any value other than madctl_expected
 * (set by the caller; -1 accepts any) sets `error`, because slice 1 does not
 * model the memory access order.
 * RAMRD answers one dummy byte, then R, G, B per pixel, each left-aligned in a
 * byte with the unused low bits zero (the real panel's low bits differ; the
 * firmware masks them off). RDDID answers zero bytes, which the firmware reads
 * as "not ST7789" and so drives the ILI9341 init sequence (lcd.c:489-491).
 *
 * Trace, one line per command, written when the next command starts, chip
 * select rises or the panel is reset:
 *   <tick> <cmd> [<param bytes>]                       for ordinary commands
 *   <tick> 2C x=<x0>..<x1> y=<y0>..<y1> px=<n> crc=<crc32>   RAMWR
 *   <tick> 2E x=<x0>..<x1> y=<y0>..<y1> px=<n> crc=<crc32>   RAMRD
 * with the tick of the command byte in decimal and bytes in hex. For RAMWR
 * the CRC-32 (IEEE) covers the pixel bytes received; for RAMRD the bytes sent
 * after the dummy byte. Parameter bytes beyond 16 are counted, not listed. */
#ifndef REFAPP_LCD_ILI9341_H
#define REFAPP_LCD_ILI9341_H

#include <stddef.h>
#include <stdint.h>

#define LCD_ILI9341_WIDTH 320
#define LCD_ILI9341_HEIGHT 240
#define LCD_ILI9341_MAX_LISTED_PARAMS 16

/* Memory bound: every growing buffer stops at max_bytes (init sets
 * SIM_MODEL_MAX_BYTES; a caller may change it after init). A write that would
 * pass it is dropped and `error` latches; from then on every record write is
 * dropped, so a record never has a hole. The caller must check `error` and
 * fail its run. */
#ifndef SIM_MODEL_MAX_BYTES
#define SIM_MODEL_MAX_BYTES ((size_t)32 << 20)
#endif

typedef struct {
  uint16_t fb[LCD_ILI9341_HEIGHT][LCD_ILI9341_WIDTH];
  /* command state */
  int have_cmd;
  uint8_t cmd;
  uint64_t cmd_tick;
  uint32_t nparam;
  uint8_t params[LCD_ILI9341_MAX_LISTED_PARAMS];
  uint16_t col0, col1, row0, row1; /* CASET / RASET window */
  uint16_t cx, cy;                 /* RAMWR / RAMRD position */
  int pix_half;                    /* RAMWR: high byte received */
  uint8_t pix_hi;
  uint32_t rd_bytes;               /* RAMRD bytes clocked out so far */
  uint32_t pixels;                 /* pixels written or read by this command */
  uint32_t crc;                    /* running CRC-32 of the stream */
  uint8_t madctl;
  int madctl_expected;             /* -1: any value */
  const char *error;               /* first model error, or NULL */
  size_t max_bytes;                /* bound of the trace */
  /* trace */
  char *text;
  size_t len;
  size_t cap;
  unsigned long commands;
  unsigned long pixels_written;
} lcd_ili9341;

void lcd_ili9341_init(lcd_ili9341 *m);
void lcd_ili9341_free(lcd_ili9341 *m);
/* One byte with chip select low; dc = 0 command, 1 data. Returns the byte the
 * panel drives on MISO during that byte. */
uint8_t lcd_ili9341_xfer(lcd_ili9341 *m, uint64_t tick, int dc, uint8_t mosi);
/* Chip select rose: the current command ends. */
void lcd_ili9341_deselect(lcd_ili9341 *m);
/* Hardware reset pulse. */
void lcd_ili9341_reset(lcd_ili9341 *m);
/* Write the framebuffer as width*height big-endian 16-bit pixels, row-major. */
void lcd_ili9341_frame_bytes(const lcd_ili9341 *m, uint8_t *out);

#endif
