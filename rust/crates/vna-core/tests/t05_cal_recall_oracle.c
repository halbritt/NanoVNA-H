/* Author oracle: recall and interpolate stored calibrations at boundary
 * cal_sweep_points (2 and SWEEP_POINTS_MAX) directly from pinned C sources. */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "hal.h"
#ifdef NANOVNA_F303
#undef STM32_I2C1_CLOCK
#endif
#include "nanovna.h"

static config_t flash_config;
static _Alignas(uint32_t) uint8_t flash_slots[SAVEAREA_MAX * SAVE_PROP_CONFIG_SIZE];
#undef SAVE_CONFIG_ADDR
#undef SAVE_PROP_CONFIG_ADDR
#define SAVE_CONFIG_ADDR ((uintptr_t)&flash_config)
#define SAVE_PROP_CONFIG_ADDR ((uintptr_t)flash_slots)
#include "data_storage.c"

config_t config;
properties_t current_props;
uint8_t sweep_mode;

bool restore_sweep_grid(void) { return false; }

int flash_program_half_word_buffer(uint16_t *dst, uint16_t *src, uint16_t size) {
  memcpy(dst, src, size);
  return 0;
}

uint32_t si5351_get_harmonic_lvl(uint32_t frequency) {
  return frequency > 20200;
}

#include "cal-interpolate.inc"

static void output(const void *bytes, size_t size) {
  if (fwrite(bytes, size, 1, stdout) != 1)
    __builtin_trap();
}

int main(void) {
  const uint16_t counts[] = { 2, SWEEP_POINTS_MAX };
  const uint32_t frequencies[] = {
    0, 10000, 15000, 20050, 20201, 25000, 30657, 40000,
  };
  for (unsigned c = 0; c < sizeof(counts) / sizeof(counts[0]); ++c) {
    memset(&current_props, 0, sizeof(current_props));
    frequency0 = 50000;
    frequency1 = 900000000;
    sweep_points = SWEEP_POINTS_MIN;
    cal_frequency0 = 10000;
    cal_frequency1 = 30657;
    cal_sweep_points = counts[c];
    cal_status = CALSTAT_ED | CALSTAT_ES | CALSTAT_ER | CALSTAT_ET | CALSTAT_EX | CALSTAT_APPLY;
    for (unsigned term = 0; term < CAL_TYPE_COUNT; ++term) {
      for (unsigned i = 0; i < SWEEP_POINTS_MAX; ++i) {
        cal_data[term][i][0] = ((int)term * 13 - 19 + (int)i * 3) / 128.0f;
        cal_data[term][i][1] = ((int)term * 7 + 11 - (int)i * 2) / 256.0f;
      }
    }
    if (caldata_save(0) != 0)
      return 1;
    output(flash_slots, sizeof(properties_t));

    memset(&current_props, 0xa5, sizeof(current_props));
    checksum_ok = 0;
    if (caldata_recall(0) != 0)
      return 2;
    output(&current_props, sizeof(properties_t));

    for (unsigned i = 0; i < sizeof(frequencies) / sizeof(frequencies[0]); ++i) {
      float terms[CAL_TYPE_COUNT][2];
      cal_interpolate(-1, frequencies[i], terms);
      output(terms, sizeof(terms));
    }
  }
  return 0;
}
