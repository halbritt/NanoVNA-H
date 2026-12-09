/* Tone DUT model. See tone_dut.h. */
#include "tone_dut.h"

#include <math.h>
#include <string.h>

#define TONE_AMPLITUDE 10000.0
#define TWO_PI 6.283185307179586476925286766559

void tone_dut_fill(const tone_dut *d, int16_t *dst, unsigned frames, int input,
                   double f_rf_hz, uint32_t f_if_hz, uint32_t fs_hz, uint64_t first) {
  double mag = 0.0, phi = 0.0;
  if (input == 0) { mag = d->refl_mag; phi = -f_rf_hz / 1e6; }
  if (input == 1) { mag = d->trans_mag; phi = -f_rf_hz / 2e6; }
  for (unsigned i = 0; i < frames; i++) {
    uint64_t k = ((uint64_t)f_if_hz * ((first + i) % fs_hz)) % fs_hz;
    double w = TWO_PI * (double)k / (double)fs_hz;
    dst[2 * i] = (int16_t)lrint(TONE_AMPLITUDE * cos(w));
    dst[2 * i + 1] = (int16_t)lrint(TONE_AMPLITUDE * mag * cos(w + phi));
  }
}

__extension__ typedef unsigned __int128 tone_u128;

void tone_dut_fill_exact(const tone_dut *d, int16_t *dst, unsigned frames, int input, int valid,
                         double f_rf_hz, int64_t if_num, uint64_t if_den, uint32_t fs_hz, uint64_t first) {
  /* |if_num|, also for INT64_MIN; a < 2^63 + 1 and first + i < 2^64, so a * n < 2^128. */
  uint64_t a = if_num < 0 ? (uint64_t)0 - (uint64_t)if_num : (uint64_t)if_num;
  tone_u128 turn = (tone_u128)if_den * fs_hz; /* one turn of the IF phase */
  if (!valid || if_den == 0 || fs_hz == 0 || a < if_den || (tone_u128)2 * a >= turn) {
    memset(dst, 0, sizeof *dst * 2u * frames);
    return;
  }
  double mag = 0.0, phi = 0.0;
  if (input == 0) { mag = d->refl_mag; phi = -f_rf_hz / 1e6; }
  if (input == 1) { mag = d->trans_mag; phi = -f_rf_hz / 2e6; }
  for (unsigned i = 0; i < frames; i++) {
    tone_u128 k = ((tone_u128)a * (first + i)) % turn;
    if (if_num < 0 && k) k = turn - k;
    double w = TWO_PI * (double)k / (double)turn;
    dst[2 * i] = (int16_t)lrint(TONE_AMPLITUDE * cos(w));
    dst[2 * i + 1] = (int16_t)lrint(TONE_AMPLITUDE * mag * cos(w + phi));
  }
}
