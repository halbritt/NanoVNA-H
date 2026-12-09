/* ABI probe (run.sh build): compiled once with the firmware flags and once
 * with the host flags. Every type that crosses bridge.h must have the same size
 * and alignment under both. The "sanity" lines must differ, or the two builds
 * did not get different flags and the probe proves nothing. */
#include <stdio.h>

#include "bridge.h"

#define P(T) printf("%-24s size %zu align %zu\n", #T, sizeof(T), (size_t)_Alignof(T))
typedef void (*thread_fn)(void *);

int main(void) {
  P(uint8_t);
  P(int16_t);
  P(uint16_t);
  P(int32_t);
  P(uint32_t);
  P(size_t);
  P(uint8_t *);
  P(const uint8_t **);
  P(int16_t *);
  P(const uint16_t *);
  P(thread_fn);
  P(void *);
  enum probe { PROBE_A };
  printf("sanity enum size %zu\n", sizeof(enum probe));
  printf("sanity char signed %d\n", (char)-1 < 0);
  return 0;
}
