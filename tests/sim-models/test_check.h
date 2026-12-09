/* CHECK for the shared models' tests: count, report, never stop early. */
#ifndef SIM_MODELS_TEST_CHECK_H
#define SIM_MODELS_TEST_CHECK_H

#include <stdio.h>

static int test_failures, test_checks;

#define CHECK(c)                                                          \
  do {                                                                    \
    test_checks++;                                                        \
    if (!(c)) {                                                           \
      fprintf(stderr, "%s:%d: failed: %s\n", __FILE__, __LINE__, #c);     \
      test_failures++;                                                    \
    }                                                                     \
  } while (0)

static int test_report(const char *name) {
  if (test_failures) {
    fprintf(stderr, "%s: %d of %d checks failed\n", name, test_failures, test_checks);
    return 1;
  }
  printf("%s: %d checks passed\n", name, test_checks);
  return 0;
}

#endif
