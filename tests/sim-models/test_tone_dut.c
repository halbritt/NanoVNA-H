/* tone_dut: an ideal device under test, so no datasheet describes it. Its
 * test checks the two codec facts its frame layout depends on, then its own
 * documented formula, measured with a DFT instead of the formula's code:
 * - TI SLAA557 2.6.3: an I2S frame carries the left channel, then the right;
 * - TI SLAA557 5.3.29: P1_R55 routes IN1R and IN3R to the right MICPGA, so
 *   the receiver selected there arrives on the right channel. The left
 *   channel carries the reference.
 * Nothing here comes from the firmware. */
#include <math.h>
#include <stdlib.h>
#include <string.h>

#include "test_check.h"
#include "tone_dut.h"

#define FS 192000u  /* sample rate */
#define FIF 12000u  /* IF: 16 samples per cycle */
#define N 960u      /* 60 whole cycles */
#define PI 3.14159265358979323846264338327950288L

typedef struct {
  long double amp, phase;
} tone;

/* Amplitude and phase at FIF of one channel of n frames, by a DFT. */
static tone measure(const int16_t *frames, unsigned n, int channel) {
  long double re = 0, im = 0;
  for (unsigned k = 0; k < n; k++) {
    long double w = 2 * PI * (long double)((FIF * (uint64_t)k) % FS) / FS;
    re += frames[2 * k + channel] * cosl(w);
    im -= frames[2 * k + channel] * sinl(w);
  }
  tone t = {2 * sqrtl(re * re + im * im) / n, atan2l(im, re)};
  return t;
}

int main(void) {
  static int16_t a[2 * N], b[2 * N];
  tone_dut d = {0.5, 0.8};

  /* Input 0, the reflection receiver: |S11| = 0.5, phase -f_rf / 1 MHz rad. */
  tone_dut_fill(&d, a, N, 0, 1e6, FIF, FS, 0);
  tone ref = measure(a, N, 0), sig = measure(a, N, 1);
  CHECK(fabsl(ref.amp - 10000) < 0.5L && fabsl(ref.phase) < 1e-4L);
  CHECK(fabsl(sig.amp / ref.amp - 0.5L) < 1e-4L && fabsl(sig.phase - ref.phase + 1.0L) < 1e-4L);

  /* Input 1, the transmission receiver: |S21| = 0.8, phase -f_rf / 2 MHz. */
  tone_dut_fill(&d, a, N, 1, 3e6, FIF, FS, 0);
  ref = measure(a, N, 0);
  sig = measure(a, N, 1);
  CHECK(fabsl(sig.amp / ref.amp - 0.8L) < 1e-4L && fabsl(sig.phase - ref.phase + 1.5L) < 1e-4L);

  /* A negative factor turns the phase by pi at the same amplitude: a short. */
  tone_dut sh = {-0.5, -0.8};
  tone_dut_fill(&sh, a, N, 0, 1e6, FIF, FS, 0);
  ref = measure(a, N, 0);
  sig = measure(a, N, 1);
  CHECK(fabsl(sig.amp / ref.amp - 0.5L) < 1e-4L && fabsl(remainderl(sig.phase - ref.phase + 1.0L - PI, 2 * PI)) < 1e-4L);

  /* Nothing routed: the right channel is silent; the reference stays. */
  tone_dut_fill(&d, a, N, -1, 1e6, FIF, FS, 0);
  int silent = 1;
  for (unsigned k = 0; k < N; k++) silent &= a[2 * k + 1] == 0;
  CHECK(silent && fabsl(measure(a, N, 0).amp - 10000) < 0.5L);

  /* The phase is reduced exactly: sample number first + m * FS gives the
   * same samples, however large the number. */
  tone_dut_fill(&d, a, N, 0, 1e6, FIF, FS, 7);
  tone_dut_fill(&d, b, N, 0, 1e6, FIF, FS, 7 + (uint64_t)FS * 1000000007u);
  CHECK(memcmp(a, b, sizeof a) == 0);

  /* The 16-bit samples reach full scale at |S| = 3.2767, the documented
   * maximum (no clamp above it: README, "Known limits"). */
  tone_dut big = {3.2767, 0.0};
  tone_dut_fill(&big, a, N, 0, 0.0, FIF, FS, 0);
  int peak = 0;
  for (unsigned k = 0; k < N; k++) peak = a[2 * k + 1] > peak ? a[2 * k + 1] : peak;
  CHECK(peak == 32767);
  /* tone_dut_fill_exact. An integer IF in range (if_den 1) gives the samples
   * of tone_dut_fill, bit for bit, for each input (2 is neither bridge). */
  int same = 1;
  for (int in = 0; in <= 2; in++) {
    tone_dut_fill(&d, a, N, in, 1e6 + 7e5 * in, FIF, FS, 12345u * (in + 1));
    tone_dut_fill_exact(&d, b, N, in, 1, 1e6 + 7e5 * in, FIF, 1, FS, 12345u * (in + 1));
    same &= memcmp(a, b, sizeof a) == 0;
  }
  CHECK(same);

  /* A negative IF (LO below RF): the real mixer's output turns the other way,
   * so against the reference the signal leads by 1 rad instead of lagging. */
  tone_dut_fill_exact(&d, a, N, 0, 1, 1e6, -(int64_t)FIF, 1, FS, 0);
  ref = measure(a, N, 0);
  sig = measure(a, N, 1);
  CHECK(fabsl(sig.amp / ref.amp - 0.5L) < 1e-4L && fabsl(remainderl(sig.phase - ref.phase - 1.0L, 2 * PI)) < 1e-4L);

  /* A rational IF, 8000.5 Hz = 16001 / 2: one second (fs samples) later the
   * half hertz has turned both channels by pi, so each sample is negated
   * (within the rounding of one LSB); two seconds later they repeat exactly. */
  tone_dut_fill_exact(&d, a, N, 1, 1, 3e6, 16001, 2, FS, 77);
  tone_dut_fill_exact(&d, b, N, 1, 1, 3e6, 16001, 2, FS, 77 + (uint64_t)FS);
  int negated = 1;
  for (unsigned k = 0; k < 2 * N; k++) negated &= abs(a[k] + b[k]) <= 1;
  CHECK(negated && memcmp(a, b, sizeof a) != 0);
  tone_dut_fill_exact(&d, b, N, 1, 1, 3e6, 16001, 2, FS, 77 + 2 * (uint64_t)FS);
  CHECK(memcmp(a, b, sizeof a) == 0);

  /* Exact silence, both channels: outputs off, IF 0, IF under 1 Hz, |IF| at
   * fs / 2 either sign. Just under fs / 2 is not silent. */
  static const int16_t zero[2 * N];
  tone_dut_fill_exact(&d, a, N, 0, 0, 1e6, FIF, 1, FS, 0);
  CHECK(memcmp(a, zero, sizeof a) == 0);
  tone_dut_fill_exact(&d, a, N, 0, 1, 1e6, 0, 1, FS, 0);
  CHECK(memcmp(a, zero, sizeof a) == 0);
  tone_dut_fill_exact(&d, a, N, 0, 1, 1e6, 1, 2, FS, 0);
  CHECK(memcmp(a, zero, sizeof a) == 0);
  tone_dut_fill_exact(&d, a, N, 0, 1, 1e6, FS / 2, 1, FS, 0);
  CHECK(memcmp(a, zero, sizeof a) == 0);
  tone_dut_fill_exact(&d, a, N, 0, 1, 1e6, -(int64_t)(FS / 2), 1, FS, 0);
  CHECK(memcmp(a, zero, sizeof a) == 0);
  tone_dut_fill_exact(&d, a, N, 0, 1, 1e6, (int64_t)FS - 1, 2, FS, 0);
  CHECK(memcmp(a, zero, sizeof a) != 0);
  return test_report("tone_dut (ideal DUT; TI SLAA557 frame layout)");
}
