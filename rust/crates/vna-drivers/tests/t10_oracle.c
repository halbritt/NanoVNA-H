/* Author oracle: compile si5351.c and tlv320aic3204.c with a stub I2C recorder. */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "hal.h"
#ifdef NANOVNA_F303
#undef STM32_I2C1_CLOCK
#define STM32_I2C1_CLOCK 72
#endif
#include "nanovna.h"

config_t config = {
  ._harmonic_freq_threshold = FREQUENCY_THRESHOLD,
  ._IF_freq = FREQUENCY_OFFSET,
  ._xtal_freq = XTALFREQ,
  ._band_mode = 2,
};

void generate_DSP_Table(int offset) {
  (void)offset;
}

static void emit_u8(uint8_t v) {
  if (fwrite(&v, 1, 1, stdout) != 1)
    __builtin_trap();
}

static void emit_u32(uint32_t v) {
  uint8_t b[4] = {
    (uint8_t)(v & 0xFFu),
    (uint8_t)((v >> 8) & 0xFFu),
    (uint8_t)((v >> 16) & 0xFFu),
    (uint8_t)((v >> 24) & 0xFFu),
  };
  if (fwrite(b, 4, 1, stdout) != 1)
    __builtin_trap();
}

bool i2c_transfer(uint8_t addr, const uint8_t *w, size_t wn) {
  emit_u8(0x01);
  emit_u8(addr);
  emit_u8((uint8_t)wn);
  if (wn > 0 && fwrite(w, 1, wn, stdout) != wn)
    __builtin_trap();
  return true;
}

void chThdSleepMicroseconds(uint32_t us) {
  emit_u8(0x02);
  emit_u32(us);
}

#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-function"
#pragma GCC diagnostic ignored "-Wunused-parameter"
#pragma GCC diagnostic ignored "-Wunused-variable"
#pragma GCC diagnostic ignored "-Wsign-compare"
#pragma GCC diagnostic ignored "-Wundef"
#include "si5351.c"
#include "tlv320aic3204.c"
#pragma GCC diagnostic pop

static bool read_exact(void *dst, size_t len) {
  return fread(dst, 1, len, stdin) == len;
}

static uint8_t read_u8(void) {
  uint8_t v = 0;
  if (!read_exact(&v, 1))
    __builtin_trap();
  return v;
}

static uint16_t read_u16(void) {
  uint8_t b[2];
  if (!read_exact(b, 2))
    __builtin_trap();
  return (uint16_t)b[0] | ((uint16_t)b[1] << 8);
}

static uint32_t read_u32(void) {
  uint8_t b[4];
  if (!read_exact(b, 4))
    __builtin_trap();
  return (uint32_t)b[0] | ((uint32_t)b[1] << 8) | ((uint32_t)b[2] << 16) | ((uint32_t)b[3] << 24);
}

int main(void) {
  uint8_t op;
  while (fread(&op, 1, 1, stdin) == 1) {
    switch (op) {
      case 0x01: {
        config._band_mode = (uint8_t)read_u16();
        si5351_init();
        break;
      }
      case 0x02: {
        uint32_t freq = read_u32();
        uint8_t ds = read_u8();
        int ret = si5351_set_frequency(freq, ds);
        emit_u8(0x03);
        emit_u32((uint32_t)ret);
        break;
      }
      case 0x03: {
        uint8_t ds = read_u8();
        si5351_set_power(ds);
        break;
      }
      case 0x04: {
        uint16_t mode = read_u16();
        si5351_set_band_mode(mode);
        break;
      }
      case 0x05: {
        uint32_t xtal = read_u32();
        si5351_set_tcxo(xtal);
        break;
      }
      case 0x06: {
        int32_t offset = (int32_t)read_u32();
        si5351_set_frequency_offset(offset);
        break;
      }
      case 0x07: {
        config._harmonic_freq_threshold = read_u32();
        break;
      }
      case 0x08: {
        si5351_disable_output();
        break;
      }
      case 0x09: {
        si5351_enable_output();
        break;
      }
      case 0x0A: {
        uint32_t freq = read_u32();
        uint32_t lvl = si5351_get_harmonic_lvl(freq);
        emit_u8(0x03);
        emit_u32(lvl);
        break;
      }
      case 0x0B: {
        uint32_t freq = si5351_get_frequency();
        emit_u8(0x03);
        emit_u32(freq);
        break;
      }
      case 0x0C: {
        uint16_t mode = read_u16();
        si5351_set_band_mode(mode);
        uint16_t count = active_band ? active_band->count : 0;
        emit_u8(0x04);
        emit_u8((uint8_t)count);
        for (uint16_t i = 0; i < count; i++) {
          const band_strategy_t *b = &band_s[i];
          emit_u32(b->freq);
          emit_u8(b->mode);
          emit_u8(b->div);
          emit_u8(b->mul);
          emit_u8(b->omul);
          emit_u8(b->pow);
          emit_u8(b->opow);
          emit_u8(b->l_gain);
          emit_u8(b->r_gain);
        }
        break;
      }
      case 0x10: {
        tlv320aic3204_init();
        break;
      }
      case 0x11: {
        uint8_t ch = read_u8();
        tlv320aic3204_select(ch);
        break;
      }
      case 0x12: {
        uint8_t l = read_u8();
        uint8_t r = read_u8();
        tlv320aic3204_set_gain(l, r);
        break;
      }
      case 0x13: {
        uint8_t page = read_u8();
        uint8_t reg = read_u8();
        uint8_t data = read_u8();
        tlv320aic3204_write_reg(page, reg, data);
        break;
      }
      default:
        fprintf(stderr, "unknown opcode 0x%02x\n", op);
        return 2;
    }
  }
  return 0;
}
