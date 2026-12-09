/* I2C bus trace with TLV320AIC3204 input-channel decode.
 *
 * Bus-level model for the whole-application host oracle (T12a). Plain C: no
 * firmware header, no global state, no enum types.
 *
 * Every write transaction becomes one trace line:
 *   <tick> W <addr7> <byte> <byte> ...[ | decode]
 * with the tick in decimal (10 us virtual ticks) and the bytes in hex.
 * Writes to the codec (7-bit address 0x18) are decoded: a write to register 0
 * selects the page, and a write that covers page 1 register 0x37 (right MICPGA
 * positive input routing) selects the measured input:
 *   IN3R (bits 3:2 non-zero) -> input 0, the reflection receiver;
 *   IN1R (bits 7:6 non-zero) -> input 1, the transmission receiver;
 *   anything else            -> input -1 (none or both).
 * The firmware's tlv320aic3204_select(0) routes IN3R and select(1) routes
 * IN1R (tlv320aic3204.c at cb6427c), so the input number is the firmware's
 * channel number. */
#ifndef REFAPP_I2C_BUS_H
#define REFAPP_I2C_BUS_H

#include <stddef.h>
#include <stdint.h>

#define I2C_BUS_CODEC_ADDR 0x18u

/* Memory bound: every growing buffer stops at max_bytes (init sets
 * SIM_MODEL_MAX_BYTES; a caller may change it after init). A write that would
 * pass it is dropped and `error` latches; from then on every record write is
 * dropped, so a record never has a hole. The caller must check `error` and
 * fail its run. */
#ifndef SIM_MODEL_MAX_BYTES
#define SIM_MODEL_MAX_BYTES ((size_t)32 << 20)
#endif

typedef struct {
  char *text;          /* trace, one line per transaction */
  size_t len;
  size_t cap;
  unsigned codec_page; /* codec page register (register 0 of every page) */
  int codec_input;     /* -1, 0 or 1, see above */
  unsigned long writes;
  size_t max_bytes;    /* bound of the trace */
  const char *error;   /* first failure, or NULL; the decode goes on */
} i2c_bus;

void i2c_bus_init(i2c_bus *b);
void i2c_bus_free(i2c_bus *b);
/* One write transaction: addr7 is the 7-bit address, w the bytes after it. */
void i2c_bus_write(i2c_bus *b, uint64_t tick, uint8_t addr7, const uint8_t *w, size_t n);
/* The codec input selected by the last routing write (-1 before any). */
int i2c_bus_codec_input(const i2c_bus *b);

#endif
