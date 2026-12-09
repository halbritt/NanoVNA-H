/* lcd_ili9341 against the ILI9341 datasheet V1.11 (ILI Technology;
 * README, "References"). Each check names the section or page it follows.
 * Nothing here comes from the firmware. The window stays below column 0xEF
 * and row 0xEF, valid whatever MADCTL B5 is (8.2.20, restriction note 1). */
#include <string.h>

#include "lcd_ili9341.h"
#include "test_check.h"

static void command(lcd_ili9341 *m, uint8_t cmd, const uint8_t *p, size_t n) {
  lcd_ili9341_xfer(m, 0, 0, cmd);
  for (size_t i = 0; i < n; i++) lcd_ili9341_xfer(m, 0, 1, p[i]);
}

/* 7.6.2 (page 63): 16 bits per pixel on the 4-line SPI, first byte
 * R4-R0 G5-G3, second byte G2-G0 B4-B0. */
static void pixel(lcd_ili9341 *m, uint16_t c) {
  lcd_ili9341_xfer(m, 0, 1, (uint8_t)(c >> 8));
  lcd_ili9341_xfer(m, 0, 1, (uint8_t)(c & 0xFF));
}

int main(void) {
  static const uint8_t caset[] = {0x00, 0x10, 0x00, 0x12}, paset[] = {0x00, 0x01, 0x00, 0x02};
  static const uint16_t px[] = {0xF800, 0x07E0, 0x001F, 0xFFFF, 0x1234, 0xABCD, 0x5555};
  lcd_ili9341 m;
  lcd_ili9341_init(&m);

  /* 8.2.20 and 8.2.21, "Default", HW reset: SC=0000h EC=00EFh, SP=0000h
   * EP=013Fh. */
  CHECK(m.col0 == 0 && m.col1 == 0x00EF && m.row0 == 0 && m.row1 == 0x013F);

  /* 8.2.20: CASET parameters SC[15:8], SC[7:0], EC[15:8], EC[7:0];
   * 8.2.21: PASET the same for pages. */
  command(&m, 0x2A, caset, sizeof caset);
  command(&m, 0x2B, paset, sizeof paset);
  CHECK(m.col0 == 0x10 && m.col1 == 0x12 && m.row0 == 1 && m.row1 == 2);

  /* 9.3 (page 208): RAMWR returns the counters to the start column and
   * page; each pixel increments the column; past EC the column returns to
   * SC and the page increments; past EP both return to the start. Seven
   * pixels in a 3 x 2 window: the seventh lands on the first. */
  command(&m, 0x2C, NULL, 0);
  for (size_t i = 0; i < sizeof px / sizeof px[0]; i++) pixel(&m, px[i]);
  CHECK(m.fb[1][0x10] == 0x5555 && m.fb[1][0x11] == 0x07E0 && m.fb[1][0x12] == 0x001F);
  CHECK(m.fb[2][0x10] == 0xFFFF && m.fb[2][0x11] == 0x1234 && m.fb[2][0x12] == 0xABCD);
  CHECK(m.fb[1][0x0F] == 0 && m.fb[1][0x13] == 0 && m.fb[0][0x10] == 0 && m.fb[3][0x10] == 0);

  /* 8.2.22: "Sending any other command can stop frame Write": the bytes
   * after a NOP are its parameters, not pixels. */
  command(&m, 0x00, NULL, 0);
  pixel(&m, 0x0F0F);
  CHECK(m.fb[1][0x11] == 0x07E0 && m.fb[1][0x10] == 0x5555);

  /* 9.3: a new RAMWR starts again at (SC, SP). */
  command(&m, 0x2C, NULL, 0);
  pixel(&m, 0x1234);
  CHECK(m.fb[1][0x10] == 0x1234);

  /* 8.2.24: RAMRD reads from (SC, SP) after one dummy parameter; 7.6.2
   * (page 64): 8 dummy clocks, then per pixel R5-R0, G5-G0 and B5-B0 in
   * D7-D2 of three bytes, D1-D0 don't care. R and B have 5 bits in the
   * 16-bit pixel and reach 6 bits through the 65k-colour look-up table
   * (page 63), so only R4-R0 (D7-D3), G5-G0 (D7-D2) and B4-B0 (D7-D3) are
   * checked. 0x1234: R 00010, G 010001, B 10100; 0x07E0: G 111111. */
  lcd_ili9341_xfer(&m, 0, 0, 0x2E);
  (void)lcd_ili9341_xfer(&m, 0, 1, 0x00); /* dummy */
  uint8_t r[6];
  for (int i = 0; i < 6; i++) r[i] = lcd_ili9341_xfer(&m, 0, 1, 0x00);
  CHECK((r[0] >> 3) == 0x02 && (r[1] >> 2) == 0x11 && (r[2] >> 3) == 0x14);
  CHECK((r[3] >> 3) == 0x00 && (r[4] >> 2) == 0x3F && (r[5] >> 3) == 0x00);

  /* 8.2.22, "Default": a HW reset does not clear the memory; the window
   * returns to its defaults (8.2.20, 8.2.21). */
  lcd_ili9341_reset(&m);
  CHECK(m.col0 == 0 && m.col1 == 0x00EF && m.row0 == 0 && m.row1 == 0x013F);
  CHECK(m.fb[1][0x10] == 0x1234 && m.fb[2][0x12] == 0xABCD);

  CHECK(m.error == NULL);
  lcd_ili9341_free(&m);
  return test_report("lcd_ili9341 (ILI9341 V1.11)");
}
