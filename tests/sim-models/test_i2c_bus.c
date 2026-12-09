/* i2c_bus against the TLV320AIC3204 Application Reference Guide, TI SLAA557
 * (November 2012; README, "References"). Each check names the section it
 * follows. Nothing here comes from the firmware. */
#include <string.h>

#include "i2c_bus.h"
#include "test_check.h"

#define W(b, addr, ...)                                        \
  do {                                                         \
    const uint8_t w_[] = {__VA_ARGS__};                        \
    i2c_bus_write((b), 0, (addr), w_, sizeof w_);              \
  } while (0)

int main(void) {
  i2c_bus b;
  i2c_bus_init(&b);

  /* 2.8.1: "will respond to the I2C address of 0011000". */
  CHECK(I2C_BUS_CODEC_ADDR == 0x18u);
  /* 5.3.29: P1_R55 resets to 00, nothing routed to the right MICPGA. */
  CHECK(i2c_bus_codec_input(&b) == -1);

  /* A write to another address does not reach the codec (0x19: the next
   * address; 0x60: another device on the bus). */
  W(&b, 0x19, 0x00, 0x01);
  W(&b, 0x19, 0x37, 0x40);
  W(&b, 0x60, 0x00, 0x01);
  W(&b, 0x60, 0x37, 0x40);
  CHECK(i2c_bus_codec_input(&b) == -1);

  /* 5.2.1: register 0 selects the page; page 0 register 55 is the MISO/MFP4
   * function control (5.2.52), not input routing. */
  W(&b, 0x18, 0x00, 0x00);
  W(&b, 0x18, 0x37, 0x40);
  CHECK(i2c_bus_codec_input(&b) == -1);

  /* 5.3.29, P1_R55 (Right MICPGA positive terminal input routing):
   * D7-D6 IN1R, D5-D4 IN2R, D3-D2 IN3R, D1-D0 IN2L; 00 not routed, 01, 10
   * and 11 routed with 10k, 20k and 40k. On the board IN1R is the
   * transmission receiver (input 1) and IN3R the reflection receiver
   * (input 0). */
  W(&b, 0x18, 0x00, 0x01);
  static const struct {
    uint8_t r55;
    int input;
  } route[] = {
      {0x40, 1}, {0x80, 1}, {0xC0, 1}, /* IN1R, each resistance */
      {0x04, 0}, {0x08, 0}, {0x0C, 0}, /* IN3R, each resistance */
      {0x00, -1},                      /* nothing routed */
      {0x10, -1}, {0x01, -1},          /* only IN2R, only IN2L */
  };
  for (size_t i = 0; i < sizeof route / sizeof route[0]; i++) {
    W(&b, 0x18, 0x37, route[i].r55);
    CHECK(i2c_bus_codec_input(&b) == route[i].input);
  }

  /* 2.8.1: without a STOP the register address auto-increments, so the
   * second data byte of a write that starts at register 54 is register 55. */
  W(&b, 0x18, 0x37, 0x00);
  W(&b, 0x18, 0x36, 0x00, 0x04);
  CHECK(i2c_bus_codec_input(&b) == 0);
  W(&b, 0x18, 0x35, 0x00, 0x00, 0x40);
  CHECK(i2c_bus_codec_input(&b) == 1);

  /* 5.3.1: the page stays selected until register 0 is written again. */
  W(&b, 0x18, 0x00, 0x00);
  W(&b, 0x18, 0x37, 0x04);
  CHECK(i2c_bus_codec_input(&b) == 1);

  /* One trace line per write transaction. */
  size_t lines = 0;
  for (size_t i = 0; i < b.len; i++) lines += b.text[i] == '\n';
  CHECK(b.writes == 21 && lines == 21 && b.error == NULL);
  i2c_bus_free(&b);
  return test_report("i2c_bus (TI SLAA557)");
}
