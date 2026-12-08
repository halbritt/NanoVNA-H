/* Author oracle: compile the actual C ABI and storage routines for each board. */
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
static const uint32_t config_address = SAVE_CONFIG_ADDR;
static const uint32_t slots_address = SAVE_PROP_CONFIG_ADDR;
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

static void fill(void *record, size_t size) {
  uint8_t *bytes = record;
  for (size_t i = 0; i < size; ++i)
    bytes[i] = (uint8_t)(17u + i * 61u + i / 256u);
}

int main(void) {
  fill(&config, sizeof(config));
  fill(&current_props, sizeof(current_props));
  config._harmonic_freq_threshold = 310000000;
  config._IF_freq = -5000;
  config._lcd_palette[31] = 0x9a12;
  current_props._sweep_points = 21;
  current_props._cal_sweep_points = SWEEP_POINTS_MAX;
  current_props._cal_status = CALSTAT_OPEN | CALSTAT_APPLY;
  current_props._trace[3].scale = -6.75f;
  current_props._markers[6].frequency = 300000000;
  current_props._cal_data[ETERM_EX][SWEEP_POINTS_MAX - 1][1] = -0.0f;
  if (config_save() != 0 || caldata_save(0) != 0)
    return 1;

  const uint32_t words[] = { 0xfba56317, 0x43218765 };
  const uint32_t metadata[] = {
    config_address, slots_address, SAVEAREA_MAX, SAVE_PROP_CONFIG_SIZE,
    FLASH_PAGESIZE, sizeof(config_t), sizeof(properties_t),
    properties_checksum_step(0x98765432, words, 5),
  };
  if (fwrite(metadata, sizeof(metadata), 1, stdout) != 1 ||
      fwrite(&flash_config, sizeof(flash_config), 1, stdout) != 1 ||
      fwrite(flash_slots, sizeof(properties_t), 1, stdout) != 1)
    return 2;
  return 0;
}
