/* Tone DUT model. See tone_dut.h. */
#include "tone_dut.h"

#include <math.h>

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
