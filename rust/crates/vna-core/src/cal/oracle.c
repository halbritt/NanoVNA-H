/* Author oracle: execute calibration functions extracted verbatim from main.c. */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "nanovna.h"

properties_t current_props;
config_t config;
float measured[2][SWEEP_POINTS_MAX][2];
uint16_t lastsaveid;
#define request_to_redraw(flags) ((void)0)

uint32_t si5351_get_harmonic_lvl(uint32_t frequency) {
  return frequency > 20200;
}

bool restore_sweep_grid(void) {
  return false; /* The oracle starts on the configured grid. */
}

void invalidate_sweep_capture(void) {}

static bool sweep(bool break_on_operation, uint16_t mask) {
  (void)break_on_operation;
  (void)mask;
  return true; /* Measurements are seeded before calling cal_collect. */
}

#include "cal-oracle-functions.inc"

static void output(const void *bytes, size_t size) {
  if (fwrite(bytes, size, 1, stdout) != 1)
    __builtin_trap();
}

static void seed_samples(unsigned scenario) {
  for (unsigned term = 0; term < CAL_TYPE_COUNT; ++term) {
    for (unsigned i = 0; i < SWEEP_POINTS_MAX; ++i) {
      cal_data[term][i][0] = ((int)term * 17 - 24 + (int)i * 2) / 128.0f;
      cal_data[term][i][1] = ((int)term * 9 + 19 - (int)i * 3) / 256.0f;
    }
  }
  if (scenario == 32) {
    memcpy(cal_data[CAL_SHORT][2], cal_data[CAL_OPEN][2], sizeof(cal_data[0][0]));
    memcpy(cal_data[CAL_THRU][2], cal_data[CAL_ISOLN][2], sizeof(cal_data[0][0]));
  }
  if (scenario == 33) {
    const uint32_t nan = 0x7fc00000;
    memcpy(&cal_data[CAL_OPEN][2][0], &nan, sizeof(nan));
    memcpy(&cal_data[CAL_THRU][2][0], &nan, sizeof(nan));
  }
}

int main(void) {
  const uint32_t frequencies[] = { 0, 10000, 11033, 20050, 20201, 21100, 30657, 40000 };
  cal_frequency0 = 10000;
  cal_frequency1 = 30657;
#ifdef NANOVNA_F303
  cal_sweep_points = SWEEP_POINTS_MAX;
#else
  cal_sweep_points = 21;
#endif
  frequency0 = cal_frequency0;
  frequency1 = cal_frequency1;
  sweep_points = cal_sweep_points;
  for (unsigned scenario = 0; scenario < 34; ++scenario) {
    seed_samples(scenario);
    cal_status = 0;
    cal_power = 0x55;
    const unsigned mask = scenario < 32 ? scenario : 31;
    for (unsigned standard = 0; standard < CAL_TYPE_COUNT; ++standard) {
      if (mask & (1u << standard)) {
        const unsigned channel = standard >= CAL_THRU;
        memset(measured[!channel], 0, sizeof(measured[!channel]));
        memcpy(measured[channel], cal_data[standard], sizeof(measured[channel]));
        current_props._power = (scenario + standard) & 3;
        cal_collect((uint16_t)standard);
        output(&cal_power, sizeof(cal_power));
      }
    }
    cal_status |= scenario % 2 ? CALSTAT_ENHANCED_RESPONSE : 0;
    cal_done();
    output(&cal_status, sizeof(cal_status));
    output(cal_data, sizeof(cal_data));
    for (unsigned i = 0; i < sizeof(frequencies) / sizeof(frequencies[0]); ++i) {
      float terms[CAL_TYPE_COUNT][2];
      float samples[4] = { 0.25f, -0.375f, 0.625f, 0.125f };
      cal_interpolate(-1, frequencies[i], terms);
      output(terms, sizeof(terms));
      apply_CH0_error_term(samples, terms);
      apply_CH1_error_term(samples, terms);
      output(samples, sizeof(samples));
    }
  }
  return 0;
}
