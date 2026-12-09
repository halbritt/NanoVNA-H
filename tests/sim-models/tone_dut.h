/* Tone device-under-test model: the audio sample blocks the codec delivers.
 *
 * Shared bus-level model (tests/sim-models/README.md). Plain C: no
 * firmware header, no global state, no enum types. Build it with strict IEEE
 * flags (no -ffast-math, no -fsingle-precision-constant, -ffp-contract=off),
 * whatever flags the firmware uses.
 *
 * Each frame is two int16 samples: left = reference, right = the input the
 * codec routes to its right channel (i2c_bus.h): input 0 the reflection
 * receiver, input 1 the transmission receiver, -1 nothing (zero).
 *   reference(n) = round(A * cos(w n))
 *   signal(n)    = round(A * m * cos(w n + phi))
 * with A = 10000, w = 2 pi f_if / fs, and for input 0 m = refl_mag,
 * phi = -f_rf / 1 MHz rad; for input 1 m = trans_mag, phi = -f_rf / 2 MHz rad
 * (the V6 spike's model). m is a signed factor: S11 = refl_mag e^(j phi), so a
 * short is refl_mag = -1, an open 1 and a load 0; a thru is trans_mag = 1. w n is reduced exactly: (f_if * n) mod fs in
 * integers, so a long run loses no phase accuracy. */
#ifndef SIM_MODELS_TONE_DUT_H
#define SIM_MODELS_TONE_DUT_H

#include <stdint.h>

typedef struct {
  double refl_mag;  /* S11 factor; negative turns the phase by pi */
  double trans_mag; /* S21 factor */
} tone_dut;

/* Fill `frames` frames (2 * frames int16) starting at sample number first. */
void tone_dut_fill(const tone_dut *d, int16_t *dst, unsigned frames, int input,
                   double f_rf_hz, uint32_t f_if_hz, uint32_t fs_hz, uint64_t first);

/* The same frames with the IF the synthesizer really makes: the signed exact
 * rational if_num / if_den Hz and the RF that si5351_decode recovers from the
 * Si5351 registers (si5351_vna_state: valid, rf_hz, if_num, if_den).
 *   reference(n) = round(A * cos(w n)), signal(n) = round(A * m * cos(w n + phi))
 * with w n = 2 pi * ((if_num * n) mod (if_den * fs)) / (if_den * fs), reduced
 * exactly in 128-bit integers. A negative IF (LO below RF) turns w n the other
 * way, so the signal's phase relative to the reference is conjugated, as a
 * real mixer does. Exact silence, every sample of both channels 0, when
 * !valid, or |IF| < 1 Hz (if_num 0 included), or |IF| >= fs / 2, as T11's feed
 * (tests/host-sim/README.md, "DUT audio feed (F4)"). For an integer IF in
 * range (if_den 1) the samples are those of tone_dut_fill, bit for bit. */
void tone_dut_fill_exact(const tone_dut *d, int16_t *dst, unsigned frames, int input, int valid,
                         double f_rf_hz, int64_t if_num, uint64_t if_den, uint32_t fs_hz, uint64_t first);

#endif
